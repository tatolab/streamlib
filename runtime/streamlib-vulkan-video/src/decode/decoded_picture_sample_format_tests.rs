// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which SPS sample formats decode, and where a picture of each sits in an
//! exported buffer.

use vulkanalia::vk;

use super::DecodedPictureSampleFormat;
use crate::VideoError;
use crate::encode::Codec;

#[test]
fn an_eight_bit_420_sps_decodes_as_nv12_on_either_codec() {
    for codec in [Codec::H264, Codec::H265] {
        assert_eq!(
            DecodedPictureSampleFormat::of_sequence_parameter_set(codec, 1, 0, 0).ok(),
            Some(DecodedPictureSampleFormat::EightBitNv12)
        );
    }
}

#[test]
fn a_main10_sps_decodes_as_p010_in_a_main10_ten_bit_session() {
    let sample_format = DecodedPictureSampleFormat::of_sequence_parameter_set(Codec::H265, 1, 2, 2)
        .expect("H.265 Main10 decodes");
    assert_eq!(sample_format, DecodedPictureSampleFormat::TenBitP010);
    assert_eq!(
        sample_format.vk_format(),
        vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16
    );
    assert_eq!(
        sample_format.vk_component_bit_depth(),
        vk::VideoComponentBitDepthFlagsKHR::_10
    );
    assert_eq!(
        sample_format.h265_profile_idc(),
        vk::video::STD_VIDEO_H265_PROFILE_IDC_MAIN_10
    );
    assert_eq!(sample_format.bytes_per_sample(), 2);
}

#[test]
fn a_ten_bit_h264_a_422_stream_and_mixed_depths_are_refused_by_name() {
    for (codec, chroma_format_idc, luma_minus8, chroma_minus8) in [
        (Codec::H264, 1, 2, 2),
        (Codec::H265, 2, 0, 0),
        (Codec::H265, 1, 2, 0),
        (Codec::H265, 1, 4, 4),
    ] {
        let refusal = DecodedPictureSampleFormat::of_sequence_parameter_set(
            codec,
            chroma_format_idc,
            luma_minus8,
            chroma_minus8,
        )
        .expect_err("not decoded");
        assert!(
            matches!(refusal, VideoError::ProjectSampleFormatNotDecoded { .. }),
            "{refusal}"
        );
        assert!(refusal.to_string().contains("not decoded"), "{refusal}");
    }
}

#[test]
fn a_p010_picture_fills_twice_the_bytes_of_an_nv12_one() {
    assert_eq!(
        DecodedPictureSampleFormat::EightBitNv12.picture_byte_size(320, 192),
        320 * 192 * 3 / 2
    );
    assert_eq!(
        DecodedPictureSampleFormat::TenBitP010.picture_byte_size(1920, 1088),
        1920 * 1088 * 3
    );
}

#[test]
fn a_p010_display_window_starts_two_bytes_a_sample_into_each_plane() {
    let (offsets, strides) = DecodedPictureSampleFormat::TenBitP010
        .display_window_plane_offsets_and_strides(1920, 1088, 8, 4);
    let row_bytes = 1920 * 2;
    assert_eq!(strides, [row_bytes, row_bytes]);
    assert_eq!(offsets[0], 4 * row_bytes + 8 * 2);
    assert_eq!(offsets[1], row_bytes * 1088 + 2 * row_bytes + 8 * 2);
}

#[test]
fn an_nv12_display_window_keeps_one_byte_a_sample() {
    let (offsets, strides) = DecodedPictureSampleFormat::EightBitNv12
        .display_window_plane_offsets_and_strides(1920, 1088, 3, 5);
    assert_eq!(strides, [1920, 1920]);
    assert_eq!(offsets, [4 * 1920 + 2, 1920 * 1088 + 2 * 1920 + 2]);
}

#[test]
fn a_decode_profile_is_named_by_its_codec_and_bit_depth() {
    assert_eq!(
        DecodedPictureSampleFormat::TenBitP010
            .decode_profile_name(vk::VideoCodecOperationFlagsKHR::DECODE_H265),
        "H.265 Main10 4:2:0 10-bit decode"
    );
    assert_eq!(
        DecodedPictureSampleFormat::EightBitNv12
            .decode_profile_name(vk::VideoCodecOperationFlagsKHR::DECODE_H264),
        "H.264 High 4:2:0 8-bit decode"
    );
    assert_eq!(
        DecodedPictureSampleFormat::EightBitNv12
            .decode_profile_name(vk::VideoCodecOperationFlagsKHR::DECODE_AV1),
        "a decode profile of another codec"
    );
}
