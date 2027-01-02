// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A video encoder node's config keys, and the session shape they resolve to
//! against the first frame.

use streamlib_video_bitstream::VideoCodecElementaryStream;

use crate::VideoCodecNodeIdentity;

/// The rate a session is minted at when the config states none.
pub const DEFAULT_ENCODE_FPS: u32 = 60;
/// Seconds between IDR sync points when the config states none.
pub const DEFAULT_KEYFRAME_INTERVAL_SECONDS: u32 = 2;

/// The bitrate [`h265_streaming_bitrate_bps`] scales from: 1080p at 60 fps.
const H265_STREAMING_BITRATE_BPS_AT_1080P60: f64 = 12_000_000.0;
/// The lowest bitrate [`h265_streaming_bitrate_bps`] gives, however small the picture.
const LEAST_H265_STREAMING_BITRATE_BPS: u32 = 1_000_000;

/// The bitrate an H.265 live stream of this size and rate is encoded at when none is set.
///
/// A larger picture or a faster stream costs less than its share of samples, as neighboring
/// samples and frames are more alike: 4K at 60 fps gets 34 Mb/s and 720p at 30 fps 4.6 Mb/s.
pub fn h265_streaming_bitrate_bps(width: u32, height: u32, frames_per_second: u32) -> u32 {
    let pictures_of_1080p = f64::from(width) * f64::from(height) / (1920.0 * 1080.0);
    let share_of_60_fps = f64::from(frames_per_second) / 60.0;
    let bitrate_bps = H265_STREAMING_BITRATE_BPS_AT_1080P60
        * pictures_of_1080p.powf(0.75)
        * share_of_60_fps.sqrt();
    (bitrate_bps.round() as u32).max(LEAST_H265_STREAMING_BITRATE_BPS)
}

/// The config keys `H264Encoder` and `H265Encoder` take, each absent unless set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VideoEncoderSettings {
    /// Expected frame width, a guardrail: a mismatching frame wins.
    pub width: Option<u32>,
    /// Expected frame height, a guardrail like `width`.
    pub height: Option<u32>,
    /// The rate sessions are minted at.
    pub fps: Option<u32>,
    /// Target bitrate; absent is [`h265_streaming_bitrate_bps`] for H.265, and a constant QP of
    /// 18 for H.264.
    pub bitrate_bps: Option<u32>,
    pub keyframe_interval_seconds: Option<u32>,
    /// The hardware encoder's analysis budget index.
    pub effort_level: Option<u32>,
}

/// The session one frame mints: the frame's extent and the rate it resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoEncodeSessionShape {
    pub width: u32,
    pub height: u32,
    pub frames_per_second: u32,
    pub keyframe_interval_seconds: u32,
    /// Absent for a constant QP.
    pub bitrate_bps: Option<u32>,
}

impl VideoEncoderSettings {
    /// Resolve the session a `frame_width` x `frame_height` frame mints: the
    /// frame's extent wins over the guardrails, with a warning, and the frame
    /// rate and bitrate are the config's, or the codec's default.
    pub fn session_shape_for_frame(
        &self,
        node: VideoCodecNodeIdentity,
        frame_width: u32,
        frame_height: u32,
    ) -> VideoEncodeSessionShape {
        let node_type_name = node.node_type_name;
        if let Some(config_width) = self.width
            && config_width != frame_width
        {
            tracing::warn!(
                node_type_name,
                config_width,
                frame_width,
                "config width does not match the incoming frame; using the frame's"
            );
        }
        if let Some(config_height) = self.height
            && config_height != frame_height
        {
            tracing::warn!(
                node_type_name,
                config_height,
                frame_height,
                "config height does not match the incoming frame; using the frame's"
            );
        }
        let frames_per_second = self.fps.unwrap_or(DEFAULT_ENCODE_FPS);
        let bitrate_bps = self.bitrate_bps.or(match node.elementary_stream {
            VideoCodecElementaryStream::H264 => None,
            VideoCodecElementaryStream::H265 => Some(h265_streaming_bitrate_bps(
                frame_width,
                frame_height,
                frames_per_second,
            )),
        });
        VideoEncodeSessionShape {
            width: frame_width,
            height: frame_height,
            frames_per_second,
            bitrate_bps,
            keyframe_interval_seconds: self
                .keyframe_interval_seconds
                .unwrap_or(DEFAULT_KEYFRAME_INTERVAL_SECONDS),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_extent_wins_over_the_guardrails() {
        let settings = VideoEncoderSettings {
            width: Some(1920),
            height: Some(1080),
            ..Default::default()
        };
        let shape =
            settings.session_shape_for_frame(VideoCodecNodeIdentity::H264_ENCODER, 1280, 720);
        assert_eq!((shape.width, shape.height), (1280, 720));
    }

    #[test]
    fn the_rate_is_the_configs_or_the_default() {
        let configured = VideoEncoderSettings {
            fps: Some(24),
            ..Default::default()
        };
        assert_eq!(
            configured
                .session_shape_for_frame(VideoCodecNodeIdentity::H264_ENCODER, 2, 2)
                .frames_per_second,
            24
        );
        assert_eq!(
            VideoEncoderSettings::default()
                .session_shape_for_frame(VideoCodecNodeIdentity::H264_ENCODER, 2, 2)
                .frames_per_second,
            DEFAULT_ENCODE_FPS
        );
    }

    #[test]
    fn the_keyframe_interval_defaults_to_two_seconds() {
        let shape = VideoEncoderSettings::default().session_shape_for_frame(
            VideoCodecNodeIdentity::H264_ENCODER,
            2,
            2,
        );
        assert_eq!(
            shape.keyframe_interval_seconds,
            DEFAULT_KEYFRAME_INTERVAL_SECONDS
        );
    }

    #[test]
    fn an_h265_stream_with_no_bitrate_set_gets_one_for_its_size_and_rate() {
        let unset = VideoEncoderSettings::default();
        let bitrate_of = |settings: &VideoEncoderSettings, node, width, height| {
            settings
                .session_shape_for_frame(node, width, height)
                .bitrate_bps
        };
        let h265 = VideoCodecNodeIdentity::H265_ENCODER;
        assert_eq!(bitrate_of(&unset, h265, 1920, 1080), Some(12_000_000));
        let h264 = VideoCodecNodeIdentity::H264_ENCODER;
        assert_eq!(bitrate_of(&unset, h264, 1920, 1080), None);
        let set = VideoEncoderSettings {
            bitrate_bps: Some(3_000_000),
            ..Default::default()
        };
        assert_eq!(bitrate_of(&set, h265, 1920, 1080), Some(3_000_000));
        assert_eq!(bitrate_of(&set, h264, 1920, 1080), Some(3_000_000));
    }

    #[test]
    fn the_h265_streaming_bitrate_grows_slower_than_the_samples_it_codes() {
        let full_hd = h265_streaming_bitrate_bps(1920, 1080, 60);
        let ultra_hd = h265_streaming_bitrate_bps(3840, 2160, 60);
        let half_rate = h265_streaming_bitrate_bps(1920, 1080, 30);
        assert!(
            ultra_hd > 2 * full_hd && ultra_hd < 4 * full_hd,
            "{ultra_hd}"
        );
        assert!(
            half_rate > full_hd / 2 && half_rate < full_hd,
            "{half_rate}"
        );
        assert_eq!(
            h265_streaming_bitrate_bps(64, 64, 1),
            LEAST_H265_STREAMING_BITRATE_BPS
        );
    }
}
