// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::rgba_or_bgra_image_to_rgba_image_conversion::texture_format_the_image_to_image_kernel_samples;
use crate::core::Error;
use crate::core::rhi::TextureFormat;

/// A frame of a format the kernel would not sample as it is stored, or no format at all, is
/// refused naming it and the two it takes.
#[test]
fn a_frame_of_a_format_the_kernel_does_not_sample_as_stored_is_refused_naming_it() {
    for (format_wire_value, named) in [
        (TextureFormat::Rgba16Float as u32, "rgba16_float"),
        (TextureFormat::Bgra8UnormSrgb as u32, "bgra8_unorm_srgb"),
        (TextureFormat::Nv12 as u32, "nv12"),
        (9_999, "an unknown texture format (9999)"),
    ] {
        let refusal = texture_format_the_image_to_image_kernel_samples(format_wire_value)
            .expect_err("the kernel does not sample it as stored");
        assert!(matches!(refusal, Error::NotSupported(_)), "{refusal}");
        let refusal = refusal.to_string();
        assert!(refusal.contains(named), "{refusal}");
        assert!(refusal.contains("rgba8_unorm and bgra8_unorm"), "{refusal}");
    }
    for format in [TextureFormat::Rgba8Unorm, TextureFormat::Bgra8Unorm] {
        assert_eq!(
            texture_format_the_image_to_image_kernel_samples(format as u32)
                .expect("the kernel samples it"),
            format
        );
    }
}
