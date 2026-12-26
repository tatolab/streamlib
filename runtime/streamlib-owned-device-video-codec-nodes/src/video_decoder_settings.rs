// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A video decoder node's config keys.

use serde::{Deserialize, Serialize};
use tatolab_module_sdk::color_space_names::ColorSpaceName;

/// The config keys `H264Decoder` and `H265Decoder` take: the extent the
/// decoded picture buffer is allocated for up front, absent to size it from
/// each SPS, and the color space the footage was shot in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoDecoderSettings {
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    /// The color space each decoded picture names; node-local, not serialized to the codec host.
    #[serde(skip)]
    pub color_space: Option<&'static ColorSpaceName>,
}

impl VideoDecoderSettings {
    /// The extent the decoder is minted with, `(0, 0)` meaning each SPS sizes
    /// it. A half-specified pair sets nothing and warns.
    pub fn decoded_picture_buffer_extent_allocated_up_front(
        &self,
        node_type_name: &str,
    ) -> (u32, u32) {
        match (self.max_width, self.max_height) {
            (Some(max_width), Some(max_height)) => (max_width, max_height),
            (None, None) => (0, 0),
            (max_width, max_height) => {
                tracing::warn!(
                    node_type_name,
                    ?max_width,
                    ?max_height,
                    "max_width and max_height size the decoded picture buffer together or not at \
                     all; sizing it from each SPS"
                );
                (0, 0)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tatolab_module_sdk::color_space_names::color_space_of_name;

    #[test]
    fn a_full_pair_caps_the_decoded_picture_buffer() {
        let settings = VideoDecoderSettings {
            max_width: Some(1920),
            max_height: Some(1088),
            ..VideoDecoderSettings::default()
        };
        assert_eq!(
            settings.decoded_picture_buffer_extent_allocated_up_front("H264Decoder"),
            (1920, 1088)
        );
    }

    #[test]
    fn an_absent_or_half_pair_sizes_from_the_first_sps() {
        assert_eq!(
            VideoDecoderSettings::default()
                .decoded_picture_buffer_extent_allocated_up_front("H264Decoder"),
            (0, 0)
        );
        let half = VideoDecoderSettings {
            max_width: Some(1920),
            max_height: None,
            ..VideoDecoderSettings::default()
        };
        assert_eq!(
            half.decoded_picture_buffer_extent_allocated_up_front("H264Decoder"),
            (0, 0)
        );
    }

    #[test]
    fn the_color_space_never_crosses_to_the_codec_host() {
        let settings = VideoDecoderSettings {
            max_width: Some(1920),
            max_height: Some(1080),
            color_space: color_space_of_name("S-Log3 S-Gamut3.Cine"),
        };
        let crossed: VideoDecoderSettings =
            rmp_serde::from_slice(&rmp_serde::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(crossed.color_space, None);
        assert_eq!(
            rmp_serde::to_vec(&settings).unwrap(),
            rmp_serde::to_vec(&(Some(1920u32), Some(1080u32))).unwrap(),
            "the codec host reads the two fields it always read"
        );
    }
}
