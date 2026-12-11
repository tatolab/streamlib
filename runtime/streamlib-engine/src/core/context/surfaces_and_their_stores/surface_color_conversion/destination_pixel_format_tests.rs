// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which textures a YCbCr source converts into.

use super::color_conversion_destination_pixel_format;
use crate::core::rhi::{PixelFormat, TextureFormat};

#[test]
fn rgba8_and_rgba16_float_textures_are_conversion_destinations() {
    assert_eq!(
        color_conversion_destination_pixel_format(TextureFormat::Rgba8Unorm).ok(),
        Some(PixelFormat::Rgba32)
    );
    assert_eq!(
        color_conversion_destination_pixel_format(TextureFormat::Rgba16Float).ok(),
        Some(PixelFormat::Rgba16Float)
    );
}

#[test]
fn a_bgra_texture_is_refused_naming_what_the_conversion_writes() {
    let refusal = color_conversion_destination_pixel_format(TextureFormat::Bgra8Unorm)
        .expect_err("the conversion writes RGBA");
    assert!(refusal.to_string().contains("rgba16_float"), "{refusal}");
}
