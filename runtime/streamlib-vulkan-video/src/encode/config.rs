// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Encoder configuration types, enums, and validation.
//!
//! Contains both the user-facing [`SimpleEncoderConfig`] and the internal
//! [`EncodeConfig`] used by the encoder pipeline.

use vulkanalia::vk;
use vulkanalia::vk::Handle;

use crate::vk_video_encoder::vk_video_encoder_def::{H264_MB_SIZE_ALIGNMENT, align_size};
use crate::vk_video_encoder::vk_video_gop_structure::{
    FrameType as GopFrameType, VkVideoGopStructure,
};
use crate::{VideoError, VideoResult};

use super::h265_syntax_flags::H265CodingTools;
use super::rate_control::RateControlShape;
use streamlib_consumer_rhi::H273ColorVui;
use streamlib_consumer_rhi::h273_color_vui::color_vui_every_engine_encoder_writes;

// ---------------------------------------------------------------------------
// FrameType (public re-export with simpler naming)
// ---------------------------------------------------------------------------

/// Frame type for encode submission.
///
/// Maps to the internal `vk_video_gop_structure::FrameType` but is presented
/// as the public API surface so callers do not need to reach into internal
/// modules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrameType {
    /// Instantaneous Decoder Refresh -- forces a clean-point.
    Idr,
    /// Intra frame (non-IDR).
    I,
    /// Predictive frame -- references previous frames.
    #[default]
    P,
    /// Bi-predictive frame -- references previous and future frames.
    B,
}

impl FrameType {
    /// Human-readable name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Idr => "IDR",
            Self::I => "I",
            Self::P => "P",
            Self::B => "B",
        }
    }
}

// ---------------------------------------------------------------------------
// RateControlMode
// ---------------------------------------------------------------------------

/// Rate control mode for the encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RateControlMode {
    /// Driver default / disabled.
    #[default]
    Default,
    /// Constant Bitrate.
    Cbr,
    /// Variable Bitrate.
    Vbr,
    /// Constant QP (no rate control).
    Cqp,
}

impl RateControlMode {
    /// Convert to the Vulkan flag equivalent.
    pub fn to_vk_flags(self) -> vk::VideoEncodeRateControlModeFlagsKHR {
        match self {
            Self::Default => vk::VideoEncodeRateControlModeFlagsKHR::DEFAULT,
            Self::Cbr => vk::VideoEncodeRateControlModeFlagsKHR::CBR,
            Self::Vbr => vk::VideoEncodeRateControlModeFlagsKHR::VBR,
            Self::Cqp => vk::VideoEncodeRateControlModeFlagsKHR::DISABLED,
        }
    }
}

// ---------------------------------------------------------------------------
// EncoderUse
// ---------------------------------------------------------------------------

/// What an encoder's stream is for, which settles how the driver is tuned, how a bitrate is
/// spent and where sync points fall.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EncoderUse {
    /// Watched as it is made: a sync point each `idr_interval_secs`, the parameter sets before
    /// each, and every picture near the same size.
    #[default]
    LiveStream,
    /// Answered as it is watched, such as a call or a remote control: a live stream whose
    /// bitrate is held tighter still, at a cost in quality.
    LowestLatency,
    /// Watched later: bits go where the picture needs them.
    Recording,
}

impl EncoderUse {
    /// The tuning mode the session, its pictures and its buffers are all made for.
    pub(crate) fn tuning_mode(self) -> vk::VideoEncodeTuningModeKHR {
        match self {
            Self::LiveStream => vk::VideoEncodeTuningModeKHR::LOW_LATENCY,
            Self::LowestLatency => vk::VideoEncodeTuningModeKHR::ULTRA_LOW_LATENCY,
            Self::Recording => vk::VideoEncodeTuningModeKHR::HIGH_QUALITY,
        }
    }

    /// Whether someone may join the stream at any time.
    pub(crate) fn is_live(self) -> bool {
        matches!(self, Self::LiveStream | Self::LowestLatency)
    }
}

// ---------------------------------------------------------------------------
// EncodeConfig
// ---------------------------------------------------------------------------

/// Internal encoder configuration.
///
/// This is the simplified configuration derived from `SimpleEncoderConfig`.
/// Internally it maps to the full `vk_encoder_config::EncoderConfig` which
/// carries all the nvpro detail fields.
#[derive(Debug, Clone)]
pub(crate) struct EncodeConfig {
    /// Encode width in pixels.
    pub(crate) width: u32,
    /// Encode height in pixels.
    pub(crate) height: u32,
    /// Frames per second (numerator).
    pub(crate) framerate_numerator: u32,
    /// Frames per second (denominator, typically 1).
    pub(crate) framerate_denominator: u32,
    /// Chroma subsampling (default: 4:2:0).
    pub(crate) chroma_subsampling: vk::VideoChromaSubsamplingFlagsKHR,
    /// Luma bit depth (default: 8).
    pub(crate) luma_bit_depth: vk::VideoComponentBitDepthFlagsKHR,
    /// Chroma bit depth (default: 8).
    pub(crate) chroma_bit_depth: vk::VideoComponentBitDepthFlagsKHR,
    /// The driver tuning every video profile of the session names.
    pub(crate) tuning_mode: vk::VideoEncodeTuningModeKHR,
    /// The rate control, held to what the driver takes once the session is configured.
    pub(crate) rate_control: RateControlShape,
    /// The H.265 coding tools on, settled from the driver's answer as the session is configured.
    pub(crate) h265_coding_tools: H265CodingTools,
    /// Quality level (0 = driver default, higher = better quality/slower).
    pub(crate) quality_level: u32,
    /// Constant QP for intra frames (used in constant-QP rate control).
    pub(crate) const_qp_intra: i32,
    /// Constant QP for P frames (used in constant-QP rate control).
    pub(crate) const_qp_inter_p: i32,
    /// Constant QP for B frames (used in constant-QP rate control).
    pub(crate) const_qp_inter_b: i32,
    /// GOP size (number of frames between I-frames, 0 = single IDR).
    pub(crate) gop_size: u32,
    /// IDR period (number of frames between IDR frames, 0 = only first frame).
    pub(crate) idr_period: u32,
    /// Number of consecutive B-frames in the GOP (0 = IP-only).
    pub(crate) num_b_frames: u8,
    /// Maximum number of DPB reference frames.
    pub(crate) max_dpb_slots: u32,
    /// Bitstream output buffer size in bytes (0 = use default 2 MiB).
    pub(crate) bitstream_buffer_size: usize,
    /// H.273 color VUI metadata to chain into the SPS. `None` skips the
    /// color_description block; an `H273ColorVui` whose every axis is
    /// `None` is equivalent. Range alone (no primaries/transfer/matrix)
    /// emits only the video_signal_type block.
    pub(crate) color_vui: Option<H273ColorVui>,
}

impl Default for EncodeConfig {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            framerate_numerator: 30,
            framerate_denominator: 1,
            chroma_subsampling: vk::VideoChromaSubsamplingFlagsKHR::_420,
            luma_bit_depth: vk::VideoComponentBitDepthFlagsKHR::_8,
            chroma_bit_depth: vk::VideoComponentBitDepthFlagsKHR::_8,
            tuning_mode: EncoderUse::default().tuning_mode(),
            rate_control: RateControlShape::without_a_bitrate(RateControlMode::Default),
            h265_coding_tools: H265CodingTools::default(),
            quality_level: 0,
            const_qp_intra: 26,
            const_qp_inter_p: 28,
            const_qp_inter_b: 30,
            gop_size: 30,
            idr_period: 60,
            num_b_frames: 0,
            max_dpb_slots: 16,
            bitstream_buffer_size: 0,
            color_vui: None,
        }
    }
}

impl EncodeConfig {
    /// Validate the configuration, returning an error on invalid parameters.
    pub(crate) fn validate(&self) -> VideoResult<()> {
        if self.width == 0 || self.height == 0 {
            return Err(VideoError::BitstreamError(
                "Encode width and height must be non-zero".to_string(),
            ));
        }
        if self.framerate_numerator == 0 || self.framerate_denominator == 0 {
            return Err(VideoError::BitstreamError(
                "Framerate numerator and denominator must be non-zero".to_string(),
            ));
        }
        if self.max_dpb_slots == 0 || self.max_dpb_slots > 16 {
            return Err(VideoError::BitstreamError(format!(
                "max_dpb_slots must be 1..=16, got {}",
                self.max_dpb_slots
            )));
        }
        Ok(())
    }

    /// Compute the aligned width for the codec block alignment.
    pub(crate) fn aligned_width(&self) -> u32 {
        align_size(self.width, H264_MB_SIZE_ALIGNMENT)
    }

    /// Compute the aligned height for the codec block alignment.
    pub(crate) fn aligned_height(&self) -> u32 {
        align_size(self.height, H264_MB_SIZE_ALIGNMENT)
    }

    /// Effective bitstream buffer size (uses default if zero).
    pub(crate) fn effective_bitstream_buffer_size(&self) -> usize {
        if self.bitstream_buffer_size > 0 {
            self.bitstream_buffer_size
        } else {
            // Default: 2 MiB or width*height (whichever is larger) to handle
            // high-quality intra frames.
            let pixel_budget = (self.width as usize) * (self.height as usize);
            pixel_budget.max(2 * 1024 * 1024)
        }
    }
}

// ---------------------------------------------------------------------------
// DPB slot tracking
// ---------------------------------------------------------------------------

/// Internal DPB slot state for the encoder.
#[derive(Debug, Clone)]
pub(crate) struct DpbSlot {
    /// Per-slot image view into one array layer of the shared DPB image.
    pub(crate) view: vk::ImageView,
    pub(crate) in_use: bool,
    pub(crate) frame_num: u64,
    pub(crate) poc: i32,
    /// H.264 picture type stored in this slot (STD_VIDEO_H264_PICTURE_TYPE_*).
    /// Used when building reference info so the driver knows whether a
    /// reference was an IDR, I, P, or B frame.
    pub(crate) pic_type: vk::video::StdVideoH264PictureType,
    /// H.265 picture type stored in this slot (STD_VIDEO_H265_PICTURE_TYPE_*).
    pub(crate) h265_pic_type: vk::video::StdVideoH265PictureType,
}

impl Default for DpbSlot {
    fn default() -> Self {
        Self {
            view: vk::ImageView::null(),
            in_use: false,
            frame_num: 0,
            poc: 0,
            pic_type: vk::video::STD_VIDEO_H264_PICTURE_TYPE_P,
            h265_pic_type: vk::video::STD_VIDEO_H265_PICTURE_TYPE_P,
        }
    }
}

// ---------------------------------------------------------------------------
// Codec / Preset / EncodePacket
// ---------------------------------------------------------------------------

/// Codec selection for [`SimpleEncoderConfig`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
}

impl Codec {
    /// The codec's name as a message spells it: `H.264` or `H.265`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::H265 => "H.265",
        }
    }
}

/// The constant QP of a [`SimpleEncoderConfig`] that states no bitrate, and a recording's GOP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// CQP qp=20, GOP=30, IP-only.
    Fast,
    /// CQP qp=18, GOP=30, IP-only: near-lossless at whatever bitrate that takes, which PSNR is
    /// scored at.
    BenchmarkCqp18,
    /// CQP qp=15, GOP=60, IP-only.
    Quality,
}

/// Encoded output packet returned by [`SimpleEncoder::submit_frame`].
#[derive(Debug, Clone)]
pub struct EncodePacket {
    /// Raw encoded bitstream data (H.264 / H.265 NAL units).
    pub data: Vec<u8>,
    /// The frame type that was encoded.
    pub frame_type: FrameType,
    /// Presentation timestamp (frame index in input order).
    pub pts: u64,
    /// `true` if this frame is an IDR keyframe.
    pub is_keyframe: bool,
    /// Monotonic timestamp in nanoseconds, passed through from the caller.
    /// `None` if the caller did not provide a timestamp.
    pub timestamp_ns: Option<i64>,
    /// How long the GPU's own encoder took over it, where its queue writes times.
    pub time_on_the_encoder: Option<std::time::Duration>,
}

// ---------------------------------------------------------------------------
// SimpleEncoderConfig
// ---------------------------------------------------------------------------

/// User-facing configuration for [`SimpleEncoder`].
///
/// Only the essentials: resolution, fps, codec, and either a preset or
/// explicit QP / bitrate.  Everything else is derived automatically.
#[derive(Debug, Clone)]
pub struct SimpleEncoderConfig {
    /// Encode width in pixels (must be > 0, even).
    pub width: u32,
    /// Encode height in pixels (must be > 0, even).
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
    /// Codec to use.
    pub codec: Codec,
    /// Quality preset.  Ignored when `qp` or `bitrate_bps` is set.
    pub preset: Preset,
    /// Explicit constant QP (overrides preset).  `None` = use preset default.
    pub qp: Option<i32>,
    /// Target bitrate in bits / second, overriding the constant QP and spent as `encoder_use`
    /// says.
    pub bitrate_bps: Option<u32>,
    /// What the stream is for.
    pub encoder_use: EncoderUse,
    /// Seconds between IDR frames of a live stream (default 2).
    pub idr_interval_secs: u32,
    /// When `true`, SPS/PPS bytes are prepended to every IDR packet.
    /// Defaults to `true` for a live stream, `false` for a recording.
    pub prepend_header_to_idr: Option<bool>,
    /// Vulkan API encoder-effort index passed via `VkVideoEncodeQualityLevelInfoKHR::quality_level`.
    /// Higher index = more analysis per frame (mode decision, RD-opt, motion search)
    /// at higher GPU cost. **NOT** an H.264/H.265 quality knob — profile, tier,
    /// `level_idc`, QP, and rate-control are configured elsewhere. Valid values
    /// are `0..VkVideoEncodeCapabilitiesKHR::max_quality_levels`; the session
    /// clamps as a safety floor. `None` uses [`default_effort_level`].
    /// This effort index does not move PSNR at fixed CQP on the reference
    /// driver.
    pub effort_level: Option<u32>,
    pub color_vui: Option<H273ColorVui>,
}

/// Default Vulkan encoder-effort index per codec.
///
/// This is the `VkVideoEncodeQualityLevelInfoKHR::quality_level` index — a
/// per-driver CPU/GPU effort knob, not a codec quality setting. On NVIDIA's
/// Vulkan Video driver (RTX 3090 reference):
/// - H.264 reports `max_quality_levels = 4`; #305's PSNR rig shows identical
///   Y PSNR across 0..=3 at CQP 18, so 0 is picked for lowest GPU cost.
/// - H.265 reports `max_quality_levels = 1`, so 0 is the only option.
///
/// The real H.265 quality knobs (SPS/PPS syntax switches, rate-control shape,
/// `tuning_mode`) are tracked separately in the follow-up backlog.
pub fn default_effort_level(codec: Codec) -> u32 {
    match codec {
        Codec::H264 => 0,
        Codec::H265 => 0,
    }
}

impl Default for SimpleEncoderConfig {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            fps: 30,
            codec: Codec::H264,
            preset: Preset::BenchmarkCqp18,
            qp: None,
            bitrate_bps: None,
            encoder_use: EncoderUse::default(),
            idr_interval_secs: 2,
            prepend_header_to_idr: None,
            effort_level: None,
            color_vui: None,
        }
    }
}

impl SimpleEncoderConfig {
    /// Validate the configuration, returning an error string on invalid
    /// parameters.
    pub fn validate(&self) -> Result<(), String> {
        if self.width == 0 {
            return Err("width must be > 0".to_string());
        }
        if self.height == 0 {
            return Err("height must be > 0".to_string());
        }
        if !self.width.is_multiple_of(2) {
            return Err(format!("width must be even, got {}", self.width));
        }
        if !self.height.is_multiple_of(2) {
            return Err(format!("height must be even, got {}", self.height));
        }
        if self.fps == 0 {
            return Err("fps must be > 0".to_string());
        }
        if let Some(qp) = self.qp
            && !(0..=51).contains(&qp)
        {
            return Err(format!("qp must be 0..=51, got {}", qp));
        }
        if let Some(br) = self.bitrate_bps
            && br == 0
        {
            return Err("bitrate_bps must be > 0 when set".to_string());
        }
        if self.encoder_use.is_live() && self.idr_interval_secs == 0 {
            return Err("idr_interval_secs must be > 0 for a live stream".to_string());
        }
        Ok(())
    }

    /// Whether SPS/PPS should be prepended to each IDR packet.
    pub(crate) fn effective_prepend_header(&self) -> bool {
        self.prepend_header_to_idr
            .unwrap_or(self.encoder_use.is_live())
    }

    /// Derive the low-level [`EncodeConfig`] from this simple config.
    pub(crate) fn to_encode_config(&self) -> EncodeConfig {
        // Derive rate control and QP from preset / overrides.
        let constant_qp = RateControlShape::without_a_bitrate(RateControlMode::Cqp);
        let (rate_control, qp_i, qp_p, qp_b) = if let Some(bitrate_bps) = self.bitrate_bps {
            (
                RateControlShape::aimed_at(bitrate_bps, self.encoder_use),
                0,
                0,
                0,
            )
        } else if let Some(qp) = self.qp {
            (constant_qp, qp, qp + 2, qp + 4)
        } else {
            match self.preset {
                Preset::Fast => (constant_qp, 20, 22, 24),
                Preset::BenchmarkCqp18 => (constant_qp, 18, 18, 20),
                Preset::Quality => (constant_qp, 15, 15, 17),
            }
        };

        // GOP size and IDR period.
        let (gop_size, idr_period, num_b) = if self.encoder_use.is_live() {
            let idr_p = self.idr_interval_secs * self.fps;
            (idr_p, idr_p, 0u8) // No B-frames in a live stream (latency)
        } else {
            match self.preset {
                Preset::Fast => (30, 60, 0),
                Preset::BenchmarkCqp18 => (30, 60, 0),
                Preset::Quality => (60, 120, 0),
            }
        };

        // Effort level is an independent knob from the preset (which controls
        // GOP / QP / B-frames). An explicit value wins; otherwise use the
        // codec-specific real-time default. The session clamps against
        // VkVideoEncodeCapabilitiesKHR::max_quality_levels as a safety floor.
        let (rate_control, tuning_mode) = {
            let mut held = rate_control;
            let env = |key: &str| std::env::var(format!("T17_{key}")).ok();
            if held.has_a_bitrate() {
                match env("mode").as_deref() {
                    Some("vbr") => held.mode = RateControlMode::Vbr,
                    Some("cbr") => held.mode = RateControlMode::Cbr,
                    _ => {}
                }
                if let Some(percent) = env("max").and_then(|v| v.parse::<u64>().ok()) {
                    held.max_bitrate = (u64::from(held.average_bitrate) * percent / 100) as u32;
                }
                if let Some(ms) = env("vbv").and_then(|v| v.parse().ok()) {
                    held.virtual_buffer_ms = ms;
                    held.initial_virtual_buffer_ms = ms / 2;
                }
            }
            let tuning = match env("tuning").as_deref() {
                Some("ull") => vk::VideoEncodeTuningModeKHR::ULTRA_LOW_LATENCY,
                Some("hq") => vk::VideoEncodeTuningModeKHR::HIGH_QUALITY,
                Some("default") => vk::VideoEncodeTuningModeKHR::DEFAULT,
                _ => self.encoder_use.tuning_mode(),
            };
            (held, tuning)
        };
        let effort = self
            .effort_level
            .unwrap_or_else(|| default_effort_level(self.codec));

        EncodeConfig {
            width: self.width,
            height: self.height,
            framerate_numerator: self.fps,
            framerate_denominator: 1,
            tuning_mode,
            rate_control,
            const_qp_intra: qp_i,
            const_qp_inter_p: qp_p,
            const_qp_inter_b: qp_b,
            quality_level: effort,
            gop_size,
            idr_period,
            num_b_frames: num_b,
            max_dpb_slots: if num_b > 0 { 6 } else { 4 },
            color_vui: Some(color_vui_every_engine_encoder_writes(self.color_vui)),
            ..Default::default()
        }
    }

    /// Build a [`VkVideoGopStructure`] matching this config.
    pub(crate) fn to_gop_structure(&self) -> VkVideoGopStructure {
        let enc_cfg = self.to_encode_config();
        VkVideoGopStructure::new(
            enc_cfg.gop_size.min(255) as u8,
            enc_cfg.idr_period as i32,
            enc_cfg.num_b_frames,
            1, // temporal_layer_count
            GopFrameType::P,
            GopFrameType::P,
            false,
            0,
        )
    }
}
