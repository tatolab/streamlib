// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The decode push-constants for 10-bit code-value samples: run through the
//! shader's `convert_color` arithmetic (mirrored here), a 10-bit code lands
//! on the value the 8-bit path computes for the same signal, its two extra
//! bits kept.

use crate::core::color::{MatrixId, PrimariesId, RangeId, ResolvedColorInfo, TransferId};
use crate::core::rhi::{ColorConverterPushConstants, SourceLayoutInfo};

fn bt709(range: RangeId) -> ResolvedColorInfo {
    ResolvedColorInfo {
        primaries: PrimariesId::Bt709,
        transfer: TransferId::Bt709,
        matrix: MatrixId::Bt709,
        range,
    }
}

fn push_constants(range: RangeId) -> ColorConverterPushConstants {
    ColorConverterPushConstants::from_resolved(
        &bt709(range),
        TransferId::Bt709,
        16,
        16,
        SourceLayoutInfo::nv12_tight(16, 16),
    )
}

/// `color_convert_common.slang`'s `convert_color`, without the transfer
/// step (the curves match) and without the clamp.
fn convert_color(ycbcr: [f32; 3], push: &ColorConverterPushConstants) -> [f32; 3] {
    let c = [
        ycbcr[0] - push.range_offset[0],
        ycbcr[1] - push.range_offset[1],
        ycbcr[2] - push.range_offset[2],
    ];
    let dot = |row: [f32; 4]| (row[0] * c[0] + row[1] * c[1] + row[2] * c[2]) / 255.0;
    [
        dot(push.matrix_row0),
        dot(push.matrix_row1),
        dot(push.matrix_row2),
    ]
}

#[test]
fn a_limited_range_ten_bit_grey_lands_on_its_code_minus_64_over_876() {
    let push = push_constants(RangeId::Limited).for_ten_bit_code_value_samples(RangeId::Limited);
    for code in [64u32, 65, 66, 67, 100, 502, 503, 940] {
        let rgb = convert_color([code as f32, 512.0, 512.0], &push);
        let expected = (code as f32 - 64.0) / 876.0;
        for channel in rgb {
            assert!(
                (channel - expected).abs() < 1e-5,
                "code {code}: {channel} vs {expected}"
            );
        }
    }
}

#[test]
fn a_limited_range_ten_bit_code_four_times_an_eight_bit_one_converts_alike() {
    let eight_bit = push_constants(RangeId::Limited);
    let ten_bit = eight_bit.for_ten_bit_code_value_samples(RangeId::Limited);
    for (y, cb, cr) in [(16u32, 128u32, 128u32), (81, 90, 240), (235, 16, 128)] {
        let from_eight_bit = convert_color([y as f32, cb as f32, cr as f32], &eight_bit);
        let from_ten_bit =
            convert_color([(y * 4) as f32, (cb * 4) as f32, (cr * 4) as f32], &ten_bit);
        for (a, b) in from_eight_bit.into_iter().zip(from_ten_bit) {
            assert!((a - b).abs() < 1e-5, "{a} vs {b}");
        }
    }
}

#[test]
fn a_full_range_ten_bit_grey_lands_on_its_code_over_1023() {
    let push = push_constants(RangeId::Full).for_ten_bit_code_value_samples(RangeId::Full);
    for code in [0u32, 1, 512, 1023] {
        let rgb = convert_color([code as f32, 512.0, 512.0], &push);
        let expected = code as f32 / 1023.0;
        for channel in rgb {
            assert!(
                (channel - expected).abs() < 1e-5,
                "code {code}: {channel} vs {expected}"
            );
        }
    }
}

#[test]
fn the_ten_bit_rescale_keeps_the_layout_and_transfer() {
    let eight_bit = push_constants(RangeId::Limited);
    let ten_bit = eight_bit.for_ten_bit_code_value_samples(RangeId::Limited);
    assert_eq!(ten_bit.range_offset, [64.0, 512.0, 512.0, 0.0]);
    assert_eq!(ten_bit.plane1_offset_bytes, eight_bit.plane1_offset_bytes);
    assert_eq!(ten_bit.transfer_in, eight_bit.transfer_in);
    assert_eq!(ten_bit.flags, eight_bit.flags);
}
