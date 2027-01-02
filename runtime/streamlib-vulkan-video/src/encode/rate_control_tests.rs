// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use vulkanalia::vk;

use super::config::{EncoderUse, RateControlMode};
use super::rate_control::*;
use crate::encode::{Codec, SimpleEncoderConfig};

const EVERY_MODE: vk::VideoEncodeRateControlModeFlagsKHR =
    vk::VideoEncodeRateControlModeFlagsKHR::from_bits_truncate(
        vk::VideoEncodeRateControlModeFlagsKHR::DISABLED.bits()
            | vk::VideoEncodeRateControlModeFlagsKHR::CBR.bits()
            | vk::VideoEncodeRateControlModeFlagsKHR::VBR.bits(),
    );
const RTX_3090_MAX_BITRATE: u64 = 120_000_000;

#[test]
fn a_live_stream_never_asks_for_more_than_its_bitrate() {
    for encoder_use in [EncoderUse::LiveStream, EncoderUse::LowestLatency] {
        let shape = RateControlShape::aimed_at(6_000_000, encoder_use, 60);
        assert_eq!(shape.average_bitrate, 6_000_000);
        assert_eq!(shape.max_bitrate, 6_000_000, "{encoder_use:?}");
        assert_eq!(shape.mode, RateControlMode::Cbr, "{encoder_use:?}");
    }
}

#[test]
fn a_recording_may_spend_twice_its_bitrate_without_overflowing() {
    let shape = RateControlShape::aimed_at(6_000_000, EncoderUse::Recording, 60);
    assert_eq!(shape.mode, RateControlMode::Vbr);
    assert_eq!(shape.max_bitrate, 12_000_000);
    let largest = RateControlShape::aimed_at(u32::MAX, EncoderUse::Recording, 60);
    assert_eq!(largest.max_bitrate, u32::MAX);
}

#[test]
fn every_use_fills_its_buffer_within_its_size() {
    for encoder_use in [
        EncoderUse::LiveStream,
        EncoderUse::LowestLatency,
        EncoderUse::Recording,
    ] {
        let shape = RateControlShape::aimed_at(1_000_000, encoder_use, 60);
        assert!(shape.virtual_buffer_ms > 0, "{encoder_use:?}");
        assert!(shape.initial_virtual_buffer_ms <= shape.virtual_buffer_ms);
    }
}

#[test]
fn bitrates_are_held_to_the_drivers_highest() {
    let held = RateControlShape::aimed_at(100_000_000, EncoderUse::Recording, 60)
        .held_to_what_the_driver_takes(EVERY_MODE, RTX_3090_MAX_BITRATE);
    assert_eq!(held.average_bitrate, 100_000_000);
    assert_eq!(held.max_bitrate, 120_000_000);
    let held = RateControlShape::aimed_at(200_000_000, EncoderUse::LiveStream, 60)
        .held_to_what_the_driver_takes(EVERY_MODE, RTX_3090_MAX_BITRATE);
    assert_eq!(
        (held.average_bitrate, held.max_bitrate),
        (120_000_000, 120_000_000)
    );
}

#[test]
fn a_bitrate_mode_the_driver_lacks_gives_way_to_the_one_it_has() {
    let only_cbr = vk::VideoEncodeRateControlModeFlagsKHR::CBR;
    let held = RateControlShape::aimed_at(6_000_000, EncoderUse::Recording, 60)
        .held_to_what_the_driver_takes(only_cbr, RTX_3090_MAX_BITRATE);
    assert_eq!(held.mode, RateControlMode::Cbr);
    assert_eq!(held.max_bitrate, held.average_bitrate);
    let only_vbr = vk::VideoEncodeRateControlModeFlagsKHR::VBR;
    let held = RateControlShape::aimed_at(6_000_000, EncoderUse::LiveStream, 60)
        .held_to_what_the_driver_takes(only_vbr, RTX_3090_MAX_BITRATE);
    assert_eq!(held.mode, RateControlMode::Vbr);
    assert_eq!(held.max_bitrate, 6_000_000);
}

#[test]
fn a_constant_qp_is_left_as_it_is() {
    let constant_qp = RateControlShape::without_a_bitrate(RateControlMode::Cqp);
    assert_eq!(
        constant_qp
            .held_to_what_the_driver_takes(vk::VideoEncodeRateControlModeFlagsKHR::empty(), 0),
        constant_qp
    );
}

#[test]
fn a_driver_that_codes_to_no_bitrate_encodes_at_a_constant_qp() {
    let asked_for = RateControlShape::aimed_at(6_000_000, EncoderUse::LiveStream, 60);
    let constant_qp = RateControlShape::without_a_bitrate(RateControlMode::Cqp);
    for (rate_control_modes, driver_max_bitrate) in [
        (
            vk::VideoEncodeRateControlModeFlagsKHR::DISABLED,
            RTX_3090_MAX_BITRATE,
        ),
        (
            vk::VideoEncodeRateControlModeFlagsKHR::empty(),
            RTX_3090_MAX_BITRATE,
        ),
        (EVERY_MODE, 0),
    ] {
        assert_eq!(
            asked_for.held_to_what_the_driver_takes(rate_control_modes, driver_max_bitrate),
            constant_qp
        );
    }
}

#[test]
fn the_lowest_latency_buffers_one_frame() {
    for (frames_per_second, buffer_ms) in [(60, 17), (30, 34)] {
        let shape =
            RateControlShape::aimed_at(6_000_000, EncoderUse::LowestLatency, frames_per_second);
        assert_eq!(shape.virtual_buffer_ms, buffer_ms);
    }
}

#[test]
fn the_h265_rate_controller_is_told_the_gop_the_stream_is_coded_in() {
    for idr_interval_secs in [1, 2, 10] {
        let gop = SimpleEncoderConfig {
            width: 1920,
            height: 1080,
            fps: 60,
            codec: Codec::H265,
            bitrate_bps: Some(12_000_000),
            idr_interval_secs,
            ..Default::default()
        }
        .to_gop_structure();
        let told = h265_rate_control_of_the_gop(&gop);
        assert_eq!(
            told.flags,
            vk::VideoEncodeH265RateControlFlagsKHR::REGULAR_GOP
                | vk::VideoEncodeH265RateControlFlagsKHR::REFERENCE_PATTERN_FLAT
        );
        assert_eq!(told.gop_frame_count, gop.gop_frame_count());
        assert_eq!(told.idr_period, idr_interval_secs * 60);
        assert!(told.idr_period >= told.gop_frame_count);
        assert_eq!(told.consecutive_b_frame_count, 0);
        assert_eq!(told.sub_layer_count, 1);
    }
}
