// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which video session decodes the active SPS's pictures, and letting go of one that cannot.

use tracing::info;
use vulkanalia::vk;

use super::SimpleDecoder;
use super::types::DecodedPictureDelivery;
use crate::VideoError;
use crate::vulkan_video_session::is_larger_than_the_device_states;

impl SimpleDecoder {
    /// The extent a session and its DPB images are created for: the
    /// configured one, or the active SPS's coded extent on each axis where
    /// that is larger. Pictures converted to RGBA get exactly their coded
    /// extent: the sampler interpolates the chroma of the last row and column
    /// with their neighbors, which past the coded picture hold no picture.
    pub(super) fn extent_the_active_sps_needs_a_session_for(&self) -> vk::Extent2D {
        extent_a_session_is_created_for(
            self.config.decoded_picture_delivery,
            (self.config.max_width, self.config.max_height),
            (self.coded_picture_width, self.coded_picture_height),
        )
    }

    /// Tear down a session created for another extent or bit depth than the
    /// active SPS's pictures need. The picture decoded last is drained first.
    pub(super) fn let_go_of_a_session_the_active_sps_does_not_fit(&mut self) {
        let needed_extent = self.extent_the_active_sps_needs_a_session_for();
        let needed_sample_format = self.decoded_picture_sample_format;
        let Some(held) = self.vk_decoder.as_ref() else {
            return;
        };
        let held_extent = held.session_extent();
        let held_sample_format = held.decoded_picture_sample_format();
        if held_extent == needed_extent && held_sample_format == needed_sample_format {
            return;
        }
        info!(
            held_width = held_extent.width,
            held_height = held_extent.height,
            held_bit_depth = held_sample_format.bit_depth(),
            needed_width = needed_extent.width,
            needed_height = needed_extent.height,
            needed_bit_depth = needed_sample_format.bit_depth(),
            "the stream's SPS states pictures the video session was not created for; \
             recreating the session"
        );
        // Dropping the decoder waits for the device to idle, so nothing still
        // reads or writes the DPB when the converter that samples it goes.
        self.vk_decoder = None;
        self.nv12_converter = None;
        self.session_configured = false;
        self.forget_every_reference_picture();
    }

    /// No picture decoded from here on refers to one decoded before: a new
    /// size or bit depth starts a new sequence, and a slot kept past it would
    /// be named at an extent its picture never had.
    pub(super) fn forget_every_reference_picture(&mut self) {
        if let Some(parser) = self.h265_parser.as_mut() {
            parser.flush_decoded_picture_buffer(true);
        }
        self.dpb_slot_in_use.fill(false);
        self.h265_dpb_to_slot.fill(-1);
        self.h264_dpb_to_slot.fill(-1);
    }
}

pub(super) fn extent_a_session_is_created_for(
    decoded_picture_delivery: DecodedPictureDelivery,
    (configured_width, configured_height): (u32, u32),
    (coded_width, coded_height): (u32, u32),
) -> vk::Extent2D {
    if decoded_picture_delivery == DecodedPictureDelivery::ReadBackRgba {
        return vk::Extent2D {
            width: coded_width,
            height: coded_height,
        };
    }
    vk::Extent2D {
        width: configured_width.max(coded_width),
        height: configured_height.max(coded_height),
    }
}

/// Whether the device states less than `refused_extent` on some axis, and
/// `configured_extent` asks for more than it states on every such axis.
fn too_large_by_the_settings_alone(
    configured_extent: vk::Extent2D,
    refused_extent: vk::Extent2D,
    largest_coded_extent: vk::Extent2D,
) -> bool {
    is_larger_than_the_device_states(refused_extent, largest_coded_extent)
        && (refused_extent.width <= largest_coded_extent.width
            || configured_extent.width > largest_coded_extent.width)
        && (refused_extent.height <= largest_coded_extent.height
            || configured_extent.height > largest_coded_extent.height)
}

/// `refusal`, naming the configured extent rather than a picture no stream
/// holds where the settings alone ask for more than the device states. A
/// refusal the stream's picture has a part in keeps the whole extent refused.
pub(super) fn refusal_naming_the_configured_extent_where_it_is_too_large(
    refusal: VideoError,
    decoded_picture_delivery: DecodedPictureDelivery,
    configured_extent: vk::Extent2D,
) -> VideoError {
    match refusal {
        VideoError::CodedPictureLargerThanTheDeviceTakes {
            codec_operation,
            coded_extent,
            largest_coded_extent,
            refusal,
        } if decoded_picture_delivery != DecodedPictureDelivery::ReadBackRgba
            && too_large_by_the_settings_alone(
                configured_extent,
                coded_extent,
                largest_coded_extent,
            ) =>
        {
            VideoError::ConfiguredDecodeExtentLargerThanTheDeviceTakes {
                codec_operation,
                configured_extent,
                largest_coded_extent,
                refusal,
            }
        }
        refusal => refusal,
    }
}
