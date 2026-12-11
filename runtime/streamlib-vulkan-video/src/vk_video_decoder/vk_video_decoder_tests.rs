// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The decoder's pure helpers: alignment, names, flags and bookkeeping.

use super::vk_video_decoder::*;
use vulkanalia::vk;

#[test]
fn test_gpu_align() {
    assert_eq!(gpu_align(0), 0);
    assert_eq!(gpu_align(1), 256);
    assert_eq!(gpu_align(256), 256);
    assert_eq!(gpu_align(257), 512);
    assert_eq!(gpu_align(511), 512);
    assert_eq!(gpu_align(512), 512);
}

#[test]
fn test_get_video_codec_string() {
    assert_eq!(
        VkVideoDecoder::get_video_codec_string(vk::VideoCodecOperationFlagsKHR::NONE),
        "None"
    );
    assert_eq!(
        VkVideoDecoder::get_video_codec_string(vk::VideoCodecOperationFlagsKHR::DECODE_H264),
        "AVC/H.264"
    );
    assert_eq!(
        VkVideoDecoder::get_video_codec_string(vk::VideoCodecOperationFlagsKHR::DECODE_H265),
        "H.265/HEVC"
    );
    assert_eq!(
        VkVideoDecoder::get_video_codec_string(vk::VideoCodecOperationFlagsKHR::DECODE_AV1),
        "AV1"
    );
}

#[test]
fn test_get_video_chroma_format_string() {
    assert_eq!(
        VkVideoDecoder::get_video_chroma_format_string(
            vk::VideoChromaSubsamplingFlagsKHR::MONOCHROME
        ),
        "YCbCr 400 (Monochrome)"
    );
    assert_eq!(
        VkVideoDecoder::get_video_chroma_format_string(vk::VideoChromaSubsamplingFlagsKHR::_420),
        "YCbCr 420"
    );
}

#[test]
fn test_image_specs_index_default() {
    let idx = ImageSpecsIndex::default();
    assert_eq!(idx.decode_dpb, INVALID_IMAGE_TYPE_IDX);
    assert_eq!(idx.decode_out, INVALID_IMAGE_TYPE_IDX);
    assert_eq!(idx.filter_out, INVALID_IMAGE_TYPE_IDX);
}

#[test]
fn test_decoder_features_flags() {
    let features =
        DecoderFeatures::ENABLE_LINEAR_OUTPUT | DecoderFeatures::ENABLE_HW_LOAD_BALANCING;
    assert!(features.contains(DecoderFeatures::ENABLE_LINEAR_OUTPUT));
    assert!(features.contains(DecoderFeatures::ENABLE_HW_LOAD_BALANCING));
    assert!(!features.contains(DecoderFeatures::ENABLE_POST_PROCESS_FILTER));
}

// test_set_export_preferences removed — set_export_preferences method was removed.

#[test]
fn test_nv_vk_decode_frame_data_resize() {
    let mut data = NvVkDecodeFrameData::new(std::ptr::null());
    let allocated = data.resize(16);
    assert_eq!(allocated, 16);
    assert_eq!(data.size(), 16);
}

#[test]
fn test_rect_default() {
    let r = Rect::default();
    assert_eq!(r.l, 0);
    assert_eq!(r.t, 0);
    assert_eq!(r.r, 0);
    assert_eq!(r.b, 0);
}
