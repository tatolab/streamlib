// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// Every format string the old SDK accepted still parses, and every
/// engine variant renders back to the string it parses from.
#[test]
fn pixel_format_names_round_trip() {
    for format in [
        PixelFormat::Bgra32,
        PixelFormat::Rgba32,
        PixelFormat::Argb32,
        PixelFormat::Rgba64,
        PixelFormat::Rgba16Float,
        PixelFormat::Rgba32Float,
        PixelFormat::Nv12VideoRange,
        PixelFormat::Nv12FullRange,
        PixelFormat::Uyvy422,
        PixelFormat::Yuyv422,
        PixelFormat::Gray8,
    ] {
        assert_eq!(parse_pixel_format_name(format.wire_name()).unwrap(), format);
    }
    assert_eq!(
        parse_pixel_format_name("bgra").unwrap(),
        PixelFormat::Bgra32,
        "the old SDK's default mnemonic must keep working"
    );
    assert!(parse_pixel_format_name("sepia").is_err());
}

/// Each single-plane texture format is one a texture can be acquired in, and
/// a planar or unknown one is refused before it reaches the parent.
#[test]
fn the_one_and_two_channel_texture_formats_are_acquired_by_name() {
    for name in [
        "r8_unorm",
        "r16_float",
        "r32_float",
        "rg16_float",
        "rgba8_unorm",
    ] {
        assert_eq!(parse_texture_format_name(name).unwrap(), name);
    }
    assert!(parse_texture_format_name("nv12").is_err());
    assert!(parse_texture_format_name("rg8_unorm").is_err());
}
