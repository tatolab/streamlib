// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The converter's decode destinations: the texture each one's kernel
//! writes, the destination each texture is, and the refusals naming them.

use super::*;

#[test]
fn the_buffer_to_image_kernel_writes_the_texture_its_destination_names() {
    assert_eq!(
        buffer_to_image_destination_texture_format(PixelFormat::Rgba32).ok(),
        Some(TextureFormat::Rgba8Unorm)
    );
    assert_eq!(
        buffer_to_image_destination_texture_format(PixelFormat::Rgba16Float).ok(),
        Some(TextureFormat::Rgba16Float)
    );
    assert!(buffer_to_image_destination_texture_format(PixelFormat::Yuyv422).is_err());
}

#[test]
fn rgba8_and_rgba16_float_textures_are_decode_destinations() {
    assert_eq!(
        buffer_to_image_destination_pixel_format(TextureFormat::Rgba8Unorm).ok(),
        Some(PixelFormat::Rgba32)
    );
    assert_eq!(
        buffer_to_image_destination_pixel_format(TextureFormat::Rgba16Float).ok(),
        Some(PixelFormat::Rgba16Float)
    );
}

#[test]
fn a_bgra_texture_is_refused_naming_every_texture_the_conversion_writes() {
    let refusal = buffer_to_image_destination_pixel_format(TextureFormat::Bgra8Unorm)
        .expect_err("the conversion writes RGBA");
    for destination in COLOR_CONVERTER_DECODE_DESTINATIONS {
        assert!(
            refusal
                .to_string()
                .contains(destination.texture_format.wire_name()),
            "{refusal}"
        );
    }
}

#[test]
fn every_decode_destination_pairs_with_each_of_its_sources_and_no_other() {
    for destination in COLOR_CONVERTER_DECODE_DESTINATIONS {
        for src in PixelFormat::EVERY_FORMAT {
            let accepted = validate_format_pair(src, destination.pixel_format).is_ok();
            let encodes_into_it =
                COLOR_CONVERTER_ENCODE_DESTINATIONS
                    .iter()
                    .any(|(encoded, sources)| {
                        *encoded == destination.pixel_format && sources.contains(&src)
                    });
            assert_eq!(
                accepted,
                destination.sources.contains(&src) || encodes_into_it,
                "{src:?} → {:?}",
                destination.pixel_format
            );
        }
    }
}

#[test]
fn an_unsupported_pair_is_refused_naming_the_pairs_the_converter_takes() {
    let refusal = validate_format_pair(PixelFormat::Nv12VideoRange, PixelFormat::Rgba16Float)
        .expect_err("NV12 decodes into RGBA8 only");
    assert!(matches!(refusal, Error::NotSupported(_)), "{refusal}");
    let message = refusal.to_string();
    assert!(
        message.contains("P010FullRange] → Rgba16Float"),
        "{message}"
    );
    assert!(message.contains("Bgra32] → Nv12VideoRange"), "{message}");
}
