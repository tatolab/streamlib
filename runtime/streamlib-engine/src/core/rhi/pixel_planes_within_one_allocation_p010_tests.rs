// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a P010 picture's planes sit: each sample a 16-bit word, so every
//! row fills twice the bytes NV12's does.

use crate::core::rhi::{PixelFormat, PixelPlanesWithinOneAllocation};

#[test]
fn tight_p010_rows_fill_two_bytes_a_sample() {
    let tight = PixelPlanesWithinOneAllocation::tightly_packed(PixelFormat::P010VideoRange, 6, 4)
        .expect("tight P010 lays out");
    assert_eq!(tight.plane_offsets_bytes(), &[0, 48]);
    assert_eq!(tight.plane_strides_bytes(), &[12, 12]);
    assert_eq!(
        PixelPlanesWithinOneAllocation::tightly_packed_byte_size(PixelFormat::P010FullRange, 6, 4)
            .expect("tight P010 sizes"),
        72
    );
}

#[test]
fn a_decoders_p010_window_reads_as_the_converters_layout() {
    // A 1920x1080 window inside a 1920x1088 coded P010 picture.
    let coded_row_bytes = 1920 * 2;
    let luma_plane_bytes = coded_row_bytes * 1088;
    let layout = PixelPlanesWithinOneAllocation::new(
        PixelFormat::P010VideoRange,
        1920,
        1080,
        luma_plane_bytes * 3 / 2,
        vec![0, luma_plane_bytes],
        vec![coded_row_bytes; 2],
        false,
    )
    .expect("a coded P010 picture holds its window")
    .color_converter_source_layout(PixelFormat::P010VideoRange)
    .expect("P010 converts");
    assert_eq!(layout.plane0_offset_bytes, 0);
    assert_eq!(layout.plane0_stride_bytes, 3840);
    assert_eq!(layout.plane1_stride_bytes, 3840);
    assert_eq!(layout.plane1_offset_bytes, 3840 * 1088);
}

#[test]
fn a_p010_row_pitch_of_one_byte_a_sample_is_refused() {
    let refusal = PixelPlanesWithinOneAllocation::new(
        PixelFormat::P010VideoRange,
        64,
        64,
        64 * 96 * 2,
        vec![0, 64 * 64],
        vec![64, 64],
        false,
    )
    .expect_err("a 64-sample P010 row fills 128 bytes");
    assert!(refusal.to_string().contains("128 bytes"), "{refusal}");
}

#[test]
fn an_odd_p010_chroma_offset_is_refused_by_the_converter() {
    let refusal = PixelPlanesWithinOneAllocation::new(
        PixelFormat::P010FullRange,
        4,
        2,
        64,
        vec![0, 17],
        vec![8, 8],
        false,
    )
    .expect("the layout fits its allocation")
    .color_converter_source_layout(PixelFormat::P010FullRange)
    .expect_err("a 16-bit sample cannot start on an odd byte");
    assert!(refusal.to_string().contains("odd"), "{refusal}");
}
