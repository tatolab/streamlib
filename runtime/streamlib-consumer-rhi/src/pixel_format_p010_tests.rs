// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The 10-bit P010 formats a Main10 decode hands the engine: their wire
//! names, CoreVideo codes and plane shape.

use crate::PixelFormat;

#[test]
fn p010_carries_corevideos_ten_bit_bi_planar_codes() {
    assert_eq!(PixelFormat::P010VideoRange.fourcc_string(), "x420");
    assert_eq!(PixelFormat::P010FullRange.fourcc_string(), "xf20");
    assert_eq!(
        PixelFormat::from_repr_value(0x78343230),
        PixelFormat::P010VideoRange
    );
    assert_eq!(
        PixelFormat::from_repr_value(0x78663230),
        PixelFormat::P010FullRange
    );
}

#[test]
fn p010_wire_names_name_their_range_and_p010_alone_is_video_range() {
    assert_eq!(PixelFormat::P010VideoRange.wire_name(), "p010_video_range");
    assert_eq!(PixelFormat::P010FullRange.wire_name(), "p010_full_range");
    assert_eq!(
        PixelFormat::parse_wire_name("P010"),
        Ok(PixelFormat::P010VideoRange)
    );
    assert_eq!(
        PixelFormat::parse_wire_name("p010_full_range"),
        Ok(PixelFormat::P010FullRange)
    );
}

#[test]
fn p010_is_two_planes_of_sixteen_bit_yuv_words() {
    for format in [PixelFormat::P010VideoRange, PixelFormat::P010FullRange] {
        assert!(format.is_yuv());
        assert!(format.is_p010());
        assert!(!format.is_rgb());
        assert_eq!(format.plane_count(), 2);
        assert_eq!(format.bits_per_component(), 16);
        assert_eq!(format.bits_per_pixel(), 24);
    }
}

#[test]
fn only_the_two_p010_formats_are_p010() {
    let p010_formats: Vec<_> = PixelFormat::EVERY_FORMAT
        .into_iter()
        .filter(PixelFormat::is_p010)
        .collect();
    assert_eq!(
        p010_formats,
        [PixelFormat::P010VideoRange, PixelFormat::P010FullRange]
    );
}
