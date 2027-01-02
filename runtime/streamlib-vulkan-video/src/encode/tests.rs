// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Unit tests for the encoder module — pure logic only (no GPU).

use super::config::*;
use super::gop::IdrsByTheClock;
use vulkanalia::vk;

// -- FrameType --

#[test]
fn test_frame_type_name() {
    assert_eq!(FrameType::Idr.name(), "IDR");
    assert_eq!(FrameType::I.name(), "I");
    assert_eq!(FrameType::P.name(), "P");
    assert_eq!(FrameType::B.name(), "B");
}

#[test]
fn test_frame_type_default() {
    assert_eq!(FrameType::default(), FrameType::P);
}

#[test]
fn test_frame_type_equality() {
    assert_eq!(FrameType::Idr, FrameType::Idr);
    assert_ne!(FrameType::Idr, FrameType::I);
    assert_ne!(FrameType::P, FrameType::B);
}

// -- RateControlMode --

#[test]
fn test_rate_control_default() {
    assert_eq!(RateControlMode::default(), RateControlMode::Default);
}

#[test]
fn test_rate_control_to_vk_flags() {
    assert_eq!(
        RateControlMode::Default.to_vk_flags(),
        vk::VideoEncodeRateControlModeFlagsKHR::DEFAULT
    );
    assert_eq!(
        RateControlMode::Cbr.to_vk_flags(),
        vk::VideoEncodeRateControlModeFlagsKHR::CBR
    );
    assert_eq!(
        RateControlMode::Vbr.to_vk_flags(),
        vk::VideoEncodeRateControlModeFlagsKHR::VBR
    );
    assert_eq!(
        RateControlMode::Cqp.to_vk_flags(),
        vk::VideoEncodeRateControlModeFlagsKHR::DISABLED
    );
}

// -- EncodeConfig validation --

#[test]
fn test_config_validate_ok() {
    let cfg = EncodeConfig {
        width: 1920,
        height: 1080,
        ..Default::default()
    };
    assert!(cfg.validate().is_ok());
}

#[test]
fn test_config_validate_zero_width() {
    let cfg = EncodeConfig {
        width: 0,
        height: 1080,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn test_config_validate_zero_height() {
    let cfg = EncodeConfig {
        width: 1920,
        height: 0,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn test_config_validate_zero_framerate() {
    let cfg = EncodeConfig {
        width: 1920,
        height: 1080,
        framerate_numerator: 0,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn test_config_validate_dpb_slots_zero() {
    let cfg = EncodeConfig {
        width: 1920,
        height: 1080,
        max_dpb_slots: 0,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn test_config_validate_dpb_slots_too_many() {
    let cfg = EncodeConfig {
        width: 1920,
        height: 1080,
        max_dpb_slots: 17,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

// -- Alignment --

#[test]
fn test_aligned_width_already_aligned() {
    let cfg = EncodeConfig {
        width: 1920,
        height: 1080,
        ..Default::default()
    };
    assert_eq!(cfg.aligned_width(), 1920);
}

#[test]
fn test_aligned_width_not_aligned() {
    let cfg = EncodeConfig {
        width: 1921,
        height: 1080,
        ..Default::default()
    };
    assert_eq!(cfg.aligned_width(), 1936);
}

#[test]
fn test_aligned_height_already_aligned() {
    let cfg = EncodeConfig {
        width: 1920,
        height: 1088,
        ..Default::default()
    };
    assert_eq!(cfg.aligned_height(), 1088);
}

#[test]
fn test_aligned_height_not_aligned() {
    let cfg = EncodeConfig {
        width: 1920,
        height: 1080,
        ..Default::default()
    };
    assert_eq!(cfg.aligned_height(), 1088);
}

// -- Bitstream buffer size --

#[test]
fn test_effective_bitstream_buffer_size_default() {
    let cfg = EncodeConfig {
        width: 1920,
        height: 1080,
        bitstream_buffer_size: 0,
        ..Default::default()
    };
    let size = cfg.effective_bitstream_buffer_size();
    assert!(size >= 2 * 1024 * 1024);
    // 1920*1080 = 2073600 < 2MiB (2097152), so 2MiB wins
    assert_eq!(size, 2 * 1024 * 1024);
}

#[test]
fn test_effective_bitstream_buffer_size_explicit() {
    let cfg = EncodeConfig {
        width: 1920,
        height: 1080,
        bitstream_buffer_size: 4 * 1024 * 1024,
        ..Default::default()
    };
    assert_eq!(cfg.effective_bitstream_buffer_size(), 4 * 1024 * 1024);
}

#[test]
fn test_effective_bitstream_buffer_size_small_resolution() {
    let cfg = EncodeConfig {
        width: 320,
        height: 240,
        bitstream_buffer_size: 0,
        ..Default::default()
    };
    assert_eq!(cfg.effective_bitstream_buffer_size(), 2 * 1024 * 1024);
}

// -- EncodeConfig defaults --

#[test]
fn test_config_defaults() {
    let cfg = EncodeConfig::default();
    assert_eq!(cfg.width, 0);
    assert_eq!(cfg.height, 0);
    assert_eq!(cfg.framerate_numerator, 30);
    assert_eq!(cfg.framerate_denominator, 1);
    assert_eq!(cfg.rate_control.mode, RateControlMode::Default);
    assert_eq!(cfg.rate_control.average_bitrate, 0);
    assert_eq!(cfg.gop_size, 30);
    assert_eq!(cfg.idr_period, 60);
    assert_eq!(cfg.num_b_frames, 0);
    assert_eq!(cfg.max_dpb_slots, 16);
    assert_eq!(cfg.const_qp_intra, 26);
    assert_eq!(cfg.const_qp_inter_p, 28);
    assert_eq!(cfg.const_qp_inter_b, 30);
}

// -- Encoder construction (no GPU) --

#[test]
fn test_encoder_config_integration() {
    // Verify the type system works end-to-end without a GPU.
    let cfg = EncodeConfig {
        width: 1920,
        height: 1080,
        ..Default::default()
    };
    assert!(cfg.validate().is_ok());
    assert_eq!(cfg.aligned_width(), 1920);
    assert_eq!(cfg.aligned_height(), 1088);
}

// ===================================================================
// SimpleEncoderConfig validation tests
// ===================================================================

#[test]
fn test_simple_config_validate_ok() {
    let cfg = SimpleEncoderConfig {
        width: 1920,
        height: 1080,
        fps: 30,
        codec: Codec::H264,
        preset: Preset::BenchmarkCqp18,
        ..Default::default()
    };
    assert!(cfg.validate().is_ok());
}

#[test]
fn test_simple_config_validate_zero_width() {
    let cfg = SimpleEncoderConfig {
        width: 0,
        height: 1080,
        fps: 30,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn test_simple_config_validate_zero_height() {
    let cfg = SimpleEncoderConfig {
        width: 1920,
        height: 0,
        fps: 30,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn test_simple_config_validate_odd_width() {
    let cfg = SimpleEncoderConfig {
        width: 1921,
        height: 1080,
        fps: 30,
        ..Default::default()
    };
    let err = cfg.validate().unwrap_err();
    assert!(err.contains("even"));
}

#[test]
fn test_simple_config_validate_odd_height() {
    let cfg = SimpleEncoderConfig {
        width: 1920,
        height: 1081,
        fps: 30,
        ..Default::default()
    };
    let err = cfg.validate().unwrap_err();
    assert!(err.contains("even"));
}

#[test]
fn test_simple_config_validate_zero_fps() {
    let cfg = SimpleEncoderConfig {
        width: 1920,
        height: 1080,
        fps: 0,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn test_simple_config_validate_qp_out_of_range() {
    let cfg = SimpleEncoderConfig {
        width: 640,
        height: 480,
        fps: 30,
        qp: Some(52),
        ..Default::default()
    };
    assert!(cfg.validate().is_err());

    let cfg2 = SimpleEncoderConfig {
        qp: Some(-1),
        ..cfg
    };
    assert!(cfg2.validate().is_err());
}

#[test]
fn test_simple_config_validate_qp_valid() {
    let cfg = SimpleEncoderConfig {
        width: 640,
        height: 480,
        fps: 30,
        qp: Some(26),
        ..Default::default()
    };
    assert!(cfg.validate().is_ok());
}

#[test]
fn test_simple_config_validate_zero_bitrate() {
    let cfg = SimpleEncoderConfig {
        width: 640,
        height: 480,
        fps: 30,
        bitrate_bps: Some(0),
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn test_simple_config_validate_live_stream_zero_idr_interval() {
    let cfg = SimpleEncoderConfig {
        width: 640,
        height: 480,
        fps: 30,
        encoder_use: EncoderUse::LiveStream,
        idr_interval_secs: 0,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn test_simple_config_validate_live_stream_ok() {
    let cfg = SimpleEncoderConfig {
        width: 640,
        height: 480,
        fps: 30,
        encoder_use: EncoderUse::LiveStream,
        idr_interval_secs: 2,
        ..Default::default()
    };
    assert!(cfg.validate().is_ok());
}

#[test]
fn the_sps_states_the_matrix_and_range_rgb_to_nv12_writes_whatever_the_source_frame_says() {
    use streamlib_consumer_rhi::H273ColorVui;
    use streamlib_consumer_rhi::h273_color_vui::{matrix, primaries, transfer};

    let vivid_camera_frame_color_vui = H273ColorVui {
        primaries: Some(primaries::SMPTE170M),
        transfer: Some(transfer::BT709),
        matrix: Some(matrix::SMPTE170M),
        full_range: Some(true),
    };
    let cfg = SimpleEncoderConfig {
        width: 1920,
        height: 1080,
        color_vui: Some(vivid_camera_frame_color_vui),
        ..Default::default()
    };
    assert_eq!(
        cfg.to_encode_config().color_vui,
        Some(H273ColorVui {
            primaries: Some(primaries::SMPTE170M),
            transfer: Some(transfer::BT709),
            matrix: Some(matrix::BT709),
            full_range: Some(false),
        })
    );
}

#[test]
fn a_source_frame_with_no_color_still_gets_an_sps_stating_bt709_limited() {
    use streamlib_consumer_rhi::H273ColorVui;
    use streamlib_consumer_rhi::h273_color_vui::matrix;

    let cfg = SimpleEncoderConfig {
        width: 320,
        height: 180,
        color_vui: None,
        ..Default::default()
    };
    assert_eq!(
        cfg.to_encode_config().color_vui,
        Some(H273ColorVui {
            primaries: None,
            transfer: None,
            matrix: Some(matrix::BT709),
            full_range: Some(false),
        })
    );
}

#[test]
fn test_simple_config_to_encode_config_preset_fast() {
    let cfg = SimpleEncoderConfig {
        width: 1920,
        height: 1080,
        fps: 30,
        preset: Preset::Fast,
        encoder_use: EncoderUse::Recording,
        ..Default::default()
    };
    let enc = cfg.to_encode_config();
    assert_eq!(enc.rate_control.mode, RateControlMode::Cqp);
    assert_eq!(enc.const_qp_intra, 20);
    assert_eq!(enc.gop_size, 30);
    assert_eq!(enc.num_b_frames, 0);
}

#[test]
fn test_simple_config_to_encode_config_preset_quality() {
    let cfg = SimpleEncoderConfig {
        width: 1920,
        height: 1080,
        fps: 30,
        preset: Preset::Quality,
        encoder_use: EncoderUse::Recording,
        ..Default::default()
    };
    let enc = cfg.to_encode_config();
    assert_eq!(enc.const_qp_intra, 15);
    assert_eq!(enc.gop_size, 60);
}

#[test]
fn test_simple_config_to_encode_config_explicit_qp() {
    let cfg = SimpleEncoderConfig {
        width: 640,
        height: 480,
        fps: 30,
        qp: Some(20),
        ..Default::default()
    };
    let enc = cfg.to_encode_config();
    assert_eq!(enc.rate_control.mode, RateControlMode::Cqp);
    assert_eq!(enc.const_qp_intra, 20);
    assert_eq!(enc.const_qp_inter_p, 22);
}

#[test]
fn test_simple_config_to_encode_config_explicit_bitrate() {
    let cfg = SimpleEncoderConfig {
        width: 640,
        height: 480,
        fps: 30,
        bitrate_bps: Some(5_000_000),
        encoder_use: EncoderUse::Recording,
        ..Default::default()
    };
    let enc = cfg.to_encode_config();
    assert_eq!(enc.rate_control.mode, RateControlMode::Vbr);
    assert_eq!(enc.rate_control.average_bitrate, 5_000_000);
    assert_eq!(enc.rate_control.max_bitrate, 10_000_000);
}

#[test]
fn a_live_streams_bitrate_is_held_to_and_a_constant_qp_carries_none() {
    let mut cfg = SimpleEncoderConfig {
        width: 1920,
        height: 1080,
        fps: 60,
        codec: Codec::H265,
        bitrate_bps: Some(12_000_000),
        ..Default::default()
    };
    let enc = cfg.to_encode_config();
    assert_eq!(enc.rate_control.average_bitrate, 12_000_000);
    assert_eq!(enc.rate_control.max_bitrate, 12_000_000);

    cfg.bitrate_bps = None;
    let enc = cfg.to_encode_config();
    assert_eq!(enc.rate_control.mode, RateControlMode::Cqp);
    assert!(!enc.rate_control.has_a_bitrate());
    assert_eq!(enc.const_qp_intra, 18);
}

#[test]
fn each_use_names_the_drivers_tuning_for_it() {
    for (encoder_use, tuning_mode) in [
        (
            EncoderUse::LiveStream,
            vk::VideoEncodeTuningModeKHR::LOW_LATENCY,
        ),
        (
            EncoderUse::LowestLatency,
            vk::VideoEncodeTuningModeKHR::ULTRA_LOW_LATENCY,
        ),
        (
            EncoderUse::Recording,
            vk::VideoEncodeTuningModeKHR::HIGH_QUALITY,
        ),
    ] {
        let cfg = SimpleEncoderConfig {
            width: 640,
            height: 480,
            encoder_use,
            ..Default::default()
        };
        assert_eq!(cfg.to_encode_config().tuning_mode, tuning_mode);
    }
}

#[test]
fn test_simple_config_to_encode_config_live_stream() {
    let cfg = SimpleEncoderConfig {
        width: 1280,
        height: 720,
        fps: 30,
        encoder_use: EncoderUse::LiveStream,
        idr_interval_secs: 2,
        ..Default::default()
    };
    let enc = cfg.to_encode_config();
    // IDR period = 2 * 30 = 60
    assert_eq!(enc.idr_period, 60);
    assert_eq!(enc.gop_size, 60);
    assert_eq!(enc.num_b_frames, 0);
}

#[test]
fn test_simple_config_effective_prepend_header() {
    let mut cfg = SimpleEncoderConfig {
        width: 640,
        height: 480,
        fps: 30,
        encoder_use: EncoderUse::Recording,
        ..Default::default()
    };
    // A recording: default false
    assert!(!cfg.effective_prepend_header());

    // A live stream: default true
    cfg.encoder_use = EncoderUse::LiveStream;
    cfg.idr_interval_secs = 2;
    assert!(cfg.effective_prepend_header());

    // Explicit override
    cfg.prepend_header_to_idr = Some(false);
    assert!(!cfg.effective_prepend_header());
}

#[test]
fn test_simple_config_default() {
    let cfg = SimpleEncoderConfig::default();
    assert_eq!(cfg.width, 0);
    assert_eq!(cfg.height, 0);
    assert_eq!(cfg.fps, 30);
    assert_eq!(cfg.codec, Codec::H264);
    assert_eq!(cfg.preset, Preset::BenchmarkCqp18);
    assert!(cfg.qp.is_none());
    assert!(cfg.bitrate_bps.is_none());
    assert_eq!(cfg.encoder_use, EncoderUse::LiveStream);
    assert_eq!(cfg.idr_interval_secs, 2);
    assert!(cfg.prepend_header_to_idr.is_none());
}

#[test]
fn test_encode_packet_clone() {
    let pkt = EncodePacket {
        data: vec![0x00, 0x00, 0x00, 0x01, 0x65],
        frame_type: FrameType::Idr,
        pts: 42,
        is_keyframe: true,
        timestamp_ns: Some(1_000_000_000),
        time_on_the_encoder: None,
    };
    let c = pkt.clone();
    assert_eq!(c.data, pkt.data);
    assert_eq!(c.pts, 42);
    assert!(c.is_keyframe);
}

#[test]
fn test_gop_structure_from_config() {
    let cfg = SimpleEncoderConfig {
        width: 640,
        height: 480,
        fps: 30,
        preset: Preset::Fast,
        encoder_use: EncoderUse::Recording,
        ..Default::default()
    };
    let gop = cfg.to_gop_structure();
    assert_eq!(gop.consecutive_b_frame_count(), 0);
    assert_eq!(gop.idr_period(), 60);
    assert_eq!(gop.gop_frame_count(), 30);
}

#[test]
fn test_gop_structure_live_stream() {
    let cfg = SimpleEncoderConfig {
        width: 640,
        height: 480,
        fps: 30,
        encoder_use: EncoderUse::LiveStream,
        idr_interval_secs: 2,
        ..Default::default()
    };
    let gop = cfg.to_gop_structure();
    assert_eq!(gop.consecutive_b_frame_count(), 0);
    assert_eq!(gop.idr_period(), 60);
}

// -- Session creation refusals --

#[test]
fn the_video_session_limit_passes_through_the_encoder_as_itself() {
    let refusal = super::session::encoder_session_creation_refusal(
        crate::VideoError::VideoSessionLimitReached {
            session_label: "encode/session".to_owned(),
        },
    );
    assert!(
        matches!(refusal, crate::VideoError::VideoSessionLimitReached { .. }),
        "{refusal:?}"
    );
}

#[test]
fn a_picture_too_large_passes_through_the_encoder_as_itself() {
    let refusal = super::session::encoder_session_creation_refusal(
        crate::VideoError::CodedPictureLargerThanTheDeviceTakes {
            codec_operation: vk::VideoCodecOperationFlagsKHR::ENCODE_H264,
            coded_extent: vk::Extent2D {
                width: 4480,
                height: 1440,
            },
            largest_coded_extent: vk::Extent2D {
                width: 4096,
                height: 4096,
            },
            refusal: Box::new(crate::VideoError::Rhi("the driver's words".to_owned())),
        },
    );
    assert!(
        matches!(
            refusal,
            crate::VideoError::CodedPictureLargerThanTheDeviceTakes { .. }
        ),
        "{refusal:?}"
    );
}

#[test]
fn any_other_video_session_refusal_names_the_encoder_session() {
    let refusal = super::session::encoder_session_creation_refusal(crate::VideoError::Rhi(
        "video session 'encode/session': create_video_session_khr failed".to_owned(),
    ));
    assert!(
        matches!(&refusal, crate::VideoError::BitstreamError(message) if message.starts_with("encoder session: ")),
        "{refusal:?}"
    );
}

// -- IDRs by the clock --

/// Which of 8 seconds of frames at `frames_per_second` are due an IDR by the clock, an IDR every
/// two seconds asked for and the first frame one.
fn frames_due_an_idr_by_the_clock(frames_per_second: i64, encoder_use: EncoderUse) -> Vec<i64> {
    let mut idrs_by_the_clock = IdrsByTheClock::of(&SimpleEncoderConfig {
        fps: 60,
        encoder_use,
        idr_interval_secs: 2,
        ..Default::default()
    });
    (0..8 * frames_per_second)
        .filter(|frame| {
            let timestamp_ns = Some(frame * (1_000_000_000 / frames_per_second));
            let is_an_idr = *frame == 0 || idrs_by_the_clock.one_is_due_at(timestamp_ns);
            if is_an_idr {
                idrs_by_the_clock.one_is_encoded_at(timestamp_ns);
            }
            is_an_idr
        })
        .collect()
}

#[test]
fn a_live_streams_idrs_are_two_seconds_apart_at_any_rate_at_or_below_the_one_told() {
    for frames_per_second in [24, 30, 60] {
        assert_eq!(
            frames_due_an_idr_by_the_clock(frames_per_second, EncoderUse::LiveStream),
            [0, 2, 4, 6].map(|seconds| seconds * frames_per_second),
            "at {frames_per_second} fps"
        );
    }
    assert_eq!(
        frames_due_an_idr_by_the_clock(30, EncoderUse::Recording),
        [0]
    );
}

#[test]
fn a_source_that_starts_over_is_due_its_next_idr_an_interval_later() {
    let second = 1_000_000_000;
    let mut idrs_by_the_clock = IdrsByTheClock::of(&SimpleEncoderConfig {
        encoder_use: EncoderUse::LiveStream,
        idr_interval_secs: 2,
        ..Default::default()
    });
    idrs_by_the_clock.one_is_encoded_at(Some(100 * second));
    assert!(!idrs_by_the_clock.one_is_due_at(Some(0)));
    assert!(!idrs_by_the_clock.one_is_due_at(Some(second)));
    assert!(idrs_by_the_clock.one_is_due_at(Some(2 * second)));
}
