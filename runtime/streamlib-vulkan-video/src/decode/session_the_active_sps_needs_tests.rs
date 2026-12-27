// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The extent a video session is created for, from the configured one and the active SPS's.

use vulkanalia::vk;

use super::session_the_active_sps_needs::{
    extent_a_session_is_created_for, refusal_naming_the_configured_extent_where_it_is_too_large,
};
use super::types::DecodedPictureDelivery;
use super::types::DecodedPictureDelivery::{ReadBackRgba, ReadBackTwoPlane420};
use crate::hardware_test_codec_device::owned_video_decode_device_on_the_first_gpu;
use crate::{Codec, SimpleDecoder, SimpleDecoderConfig, VideoError};

fn extent(width: u32, height: u32) -> vk::Extent2D {
    vk::Extent2D { width, height }
}

#[test]
fn a_session_without_a_configured_extent_is_created_for_each_spss_own() {
    assert_eq!(
        extent_a_session_is_created_for(ReadBackTwoPlane420, (0, 0), (1280, 720)),
        extent(1280, 720)
    );
    assert_eq!(
        extent_a_session_is_created_for(ReadBackTwoPlane420, (0, 0), (640, 368)),
        extent(640, 368)
    );
}

#[test]
fn a_picture_inside_the_configured_extent_keeps_the_session_created_for_it() {
    assert_eq!(
        extent_a_session_is_created_for(ReadBackTwoPlane420, (1920, 1088), (640, 368)),
        extent(1920, 1088)
    );
}

#[test]
fn a_picture_past_the_configured_extent_gets_a_session_it_fits_in() {
    assert_eq!(
        extent_a_session_is_created_for(ReadBackTwoPlane420, (1920, 1080), (1920, 1088)),
        extent(1920, 1088)
    );
    assert_eq!(
        extent_a_session_is_created_for(ReadBackTwoPlane420, (1920, 1080), (1088, 1920)),
        extent(1920, 1920)
    );
}

#[test]
fn a_picture_converted_to_rgba_gets_a_session_of_its_own_extent() {
    assert_eq!(
        extent_a_session_is_created_for(ReadBackRgba, (1920, 1088), (640, 368)),
        extent(640, 368)
    );
    assert_eq!(
        extent_a_session_is_created_for(ReadBackRgba, (640, 368), (1920, 1088)),
        extent(1920, 1088)
    );
}

fn the_refusal_of_a_session_too_large(
    decoded_picture_delivery: DecodedPictureDelivery,
    configured_extent: vk::Extent2D,
) -> String {
    refusal_naming_the_configured_extent_where_it_is_too_large(
        VideoError::CodedPictureLargerThanTheDeviceTakes {
            codec_operation: vk::VideoCodecOperationFlagsKHR::DECODE_H264,
            coded_extent: extent(8192, 8192),
            largest_coded_extent: extent(4096, 4096),
            refusal: Box::new(VideoError::Rhi("the driver's words".to_owned())),
        },
        decoded_picture_delivery,
        configured_extent,
    )
    .to_string()
}

#[test]
fn a_session_too_large_for_its_settings_is_refused_naming_them() {
    assert_eq!(
        the_refusal_of_a_session_too_large(ReadBackTwoPlane420, extent(8192, 8192)),
        "the decoder's max_width 8192 and max_height 8192 are more than this GPU states it takes, \
         H.264 decode up to 4096x4096, and no session opened for them: the driver's words"
    );
}

#[test]
fn a_session_too_large_for_its_pictures_is_refused_naming_them() {
    for (delivery, configured_extent) in [
        (ReadBackTwoPlane420, extent(0, 0)),
        (ReadBackTwoPlane420, extent(4096, 4096)),
        (ReadBackTwoPlane420, extent(8192, 1080)),
        (ReadBackTwoPlane420, extent(5000, 5000)),
        (ReadBackRgba, extent(8192, 8192)),
    ] {
        assert_eq!(
            the_refusal_of_a_session_too_large(delivery, configured_extent),
            "a picture coded at 8192x8192 is larger than this GPU states it takes, H.264 \
             decode up to 4096x4096, and no session opened for it: the driver's words"
        );
    }
}

/// Wider than any GPU decodes.
const TOO_WIDE_FOR_EVERY_GPU: u32 = 32_768;

fn a_decoder_configured_for((max_width, max_height): (u32, u32)) -> Option<SimpleDecoder> {
    Some(
        SimpleDecoder::new(
            owned_video_decode_device_on_the_first_gpu()?,
            SimpleDecoderConfig {
                codec: Codec::H264,
                max_width,
                max_height,
                decoded_picture_delivery: ReadBackTwoPlane420,
                ..SimpleDecoderConfig::default()
            },
        )
        .expect("a decoder on the owned device"),
    )
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — needs Vulkan Video decode; set --features hardware-tests"
)]
fn a_decoder_refuses_pictures_larger_than_the_gpu_decodes() {
    let Some(mut decoder) = a_decoder_configured_for((0, 0)) else {
        return;
    };
    let refusal = decoder
        .start_a_vk_decoder(TOO_WIDE_FOR_EVERY_GPU, 256)
        .err()
        .expect("no session decodes the picture");
    assert!(
        matches!(
            refusal,
            VideoError::CodedPictureLargerThanTheDeviceTakes { .. }
        ),
        "{refusal}"
    );
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — needs Vulkan Video decode; set --features hardware-tests"
)]
fn a_decoder_refuses_settings_larger_than_the_gpu_decodes() {
    let Some(mut decoder) = a_decoder_configured_for((TOO_WIDE_FOR_EVERY_GPU, 256)) else {
        return;
    };
    let refusal = decoder
        .pre_initialize_session()
        .expect_err("no session decodes pictures that wide");
    assert!(
        matches!(
            refusal,
            VideoError::ConfiguredDecodeExtentLargerThanTheDeviceTakes { .. }
        ),
        "{refusal}"
    );
}
