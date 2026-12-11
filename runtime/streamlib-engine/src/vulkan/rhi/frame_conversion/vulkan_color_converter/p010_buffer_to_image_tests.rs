// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! P010 sources: which pairs the converter takes, and on a device, a 10-bit
//! picture converted into an RGBA16F texture whose values keep its codes.

use super::tests::{
    allocate_storage_target_of_format_in_general, host_visible_storage_buffer_holding, try_device,
};
use super::*;

use crate::core::color::{MatrixId, PrimariesId, RangeId};
use crate::core::rhi::{TextureReadbackDescriptor, TextureSourceLayout};
use crate::vulkan::rhi::VulkanTextureReadback;

#[test]
fn p010_converts_into_rgba8_and_rgba16f() {
    for src in [PixelFormat::P010VideoRange, PixelFormat::P010FullRange] {
        for dst in [PixelFormat::Rgba32, PixelFormat::Rgba16Float] {
            validate_format_pair(src, dst).expect("P010 decodes into RGBA");
        }
    }
}

#[test]
fn p010_into_a_ycbcr_destination_and_nv12_into_rgba16f_are_refused() {
    for (src, dst) in [
        (PixelFormat::P010VideoRange, PixelFormat::Nv12VideoRange),
        (PixelFormat::P010FullRange, PixelFormat::Yuyv422),
        (PixelFormat::Nv12VideoRange, PixelFormat::Rgba16Float),
    ] {
        let refusal = validate_format_pair(src, dst).expect_err("no kernel converts this pair");
        assert!(matches!(refusal, Error::NotSupported(_)), "{refusal}");
    }
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1F);
    let mantissa = f32::from(bits & 0x3FF);
    match exponent {
        0 => sign * mantissa * 2f32.powi(-24),
        31 => f32::NAN,
        _ => sign * (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// The RGBA16F texture a limited-range BT.709 P010 picture converts into,
/// one luma code a column of `luma_codes` over neutral chroma, read back as
/// one `[r, g, b]` a column from its first row.
fn rgba16f_columns_of_a_limited_range_p010_luma_row(
    device: &Arc<HostVulkanDevice>,
    luma_codes: &[u16],
) -> Vec<[f32; 3]> {
    let width = u32::try_from(luma_codes.len()).expect("a narrow row");
    let height = 4u32;
    let mut p010_bytes = Vec::new();
    for _row in 0..height {
        for code in luma_codes {
            p010_bytes.extend_from_slice(&(code << 6).to_le_bytes());
        }
    }
    for _row in 0..height / 2 {
        for _pair in 0..width / 2 {
            p010_bytes.extend_from_slice(&(512u16 << 6).to_le_bytes());
            p010_bytes.extend_from_slice(&(512u16 << 6).to_le_bytes());
        }
    }
    let row_bytes = width * 2;
    let source = host_visible_storage_buffer_holding(device, p010_bytes.len(), &[(0, &p010_bytes)]);
    let converter = VulkanColorConverter::new(
        device,
        PixelFormat::P010VideoRange,
        PixelFormat::Rgba16Float,
    )
    .expect("converter construction");
    let info = ResolvedColorInfo {
        primaries: PrimariesId::Bt709,
        transfer: TransferId::Bt709,
        matrix: MatrixId::Bt709,
        range: RangeId::Limited,
    };
    let output_texture = allocate_storage_target_of_format_in_general(
        device,
        width,
        height,
        TextureFormat::Rgba16Float,
    );
    converter
        .prepare_buffer_to_image(
            &source,
            SourceLayoutInfo::two_plane_420_starting_at(
                0,
                row_bytes,
                row_bytes,
                row_bytes * height,
            ),
            &output_texture,
            &info,
            TransferId::Bt709,
        )
        .expect("prepare")
        .dispatch(
            width.div_ceil(COLOR_CONVERTER_WORKGROUP_SIZE),
            height.div_ceil(COLOR_CONVERTER_WORKGROUP_SIZE),
            1,
        )
        .expect("dispatch");
    let readback = VulkanTextureReadback::new(
        device,
        &TextureReadbackDescriptor {
            label: "p010-to-rgba16f-test-readback",
            format: TextureFormat::Rgba16Float,
            width,
            height,
        },
    )
    .expect("readback handle");
    let ticket = readback
        .submit(&output_texture, TextureSourceLayout::General)
        .expect("readback submit");
    let texels = readback
        .wait_and_read(ticket, u64::MAX)
        .expect("readback wait")
        .to_vec();
    (0..width as usize)
        .map(|column| {
            let texel = &texels[column * 8..column * 8 + 8];
            std::array::from_fn(|channel| {
                half_to_f32(u16::from_le_bytes([
                    texel[channel * 2],
                    texel[channel * 2 + 1],
                ]))
            })
        })
        .collect()
}

/// Half the step between neighbouring half floats around `value`: what a
/// conversion rounding to the nearest half float may be off by.
fn half_a_half_float_step_around(value: f32) -> f32 {
    let normal_exponent = value.abs().log2().floor().max(-14.0);
    2f32.powf(normal_exponent - 11.0)
}

/// Asserts every column of `columns` holds `(code − 64) / 876` for its luma
/// code in every channel, rounded to the nearest half float, so that
/// `64 + 876 v` rounds back to the code.
fn assert_columns_land_on_their_ten_bit_codes(luma_codes: &[u16], columns: &[[f32; 3]]) {
    for (column, (code, rgb)) in luma_codes.iter().zip(columns).enumerate() {
        let expected = (f32::from(*code) - 64.0) / 876.0;
        let tolerance = half_a_half_float_step_around(expected) + 1e-6;
        for (channel, value) in rgb.iter().enumerate() {
            assert!(
                (value - expected).abs() <= tolerance,
                "column {column} (code {code}) channel {channel}: {value} vs {expected}"
            );
            assert_eq!(
                (64.0 + 876.0 * value).round(),
                f32::from(*code),
                "column {column} channel {channel}: {value} recovers no code {code}"
            );
        }
    }
}

/// A limited-range BT.709 P010 grey ramp, one 10-bit luma code a column,
/// lands in an RGBA16F texture on `(code − 64) / 876` in every channel —
/// codes one apart stay apart, which an 8-bit destination cannot hold.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_limited_range_p010_ramp_lands_in_rgba16f_on_its_ten_bit_codes() {
    let Some(device) = try_device() else { return };
    let luma_codes: Vec<u16> = (400..464).collect();
    let columns = rgba16f_columns_of_a_limited_range_p010_luma_row(&device, &luma_codes);
    assert_columns_land_on_their_ten_bit_codes(&luma_codes, &columns);
}

/// Codes above white (940) and below black (64) land above 1 and below 0
/// in an RGBA16F texture rather than clipped, so `(64 + 876 v) / 1023`
/// recovers each code.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn p010_codes_above_white_and_below_black_survive_into_rgba16f() {
    let Some(device) = try_device() else { return };
    let luma_codes: Vec<u16> = (0..16u16)
        .map(|step| step * 4)
        .chain((0..16u16).map(|step| 944 + step * 5))
        .collect();
    let columns = rgba16f_columns_of_a_limited_range_p010_luma_row(&device, &luma_codes);
    assert!(columns.iter().any(|rgb| rgb[0] > 1.05), "{columns:?}");
    assert!(columns.iter().any(|rgb| rgb[0] < -0.05), "{columns:?}");
    assert_columns_land_on_their_ten_bit_codes(&luma_codes, &columns);
}

/// The RGBA8 variant keeps clamping: codes above white and below black
/// land on 255 and 0.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn p010_codes_above_white_and_below_black_clamp_in_rgba8() {
    let Some(device) = try_device() else { return };
    let luma_codes = [0u16, 32, 60, 944, 1000, 1019];
    let width = luma_codes.len() as u32;
    let height = 2u32;
    let mut p010_bytes = Vec::new();
    for _row in 0..height {
        for code in luma_codes {
            p010_bytes.extend_from_slice(&(code << 6).to_le_bytes());
        }
    }
    for _pair in 0..width / 2 {
        p010_bytes.extend_from_slice(&(512u16 << 6).to_le_bytes());
        p010_bytes.extend_from_slice(&(512u16 << 6).to_le_bytes());
    }
    let row_bytes = width * 2;
    let source =
        host_visible_storage_buffer_holding(&device, p010_bytes.len(), &[(0, &p010_bytes)]);
    let converter =
        VulkanColorConverter::new(&device, PixelFormat::P010VideoRange, PixelFormat::Rgba32)
            .expect("converter construction");
    let info = ResolvedColorInfo {
        primaries: PrimariesId::Bt709,
        transfer: TransferId::Bt709,
        matrix: MatrixId::Bt709,
        range: RangeId::Limited,
    };
    let output_texture = allocate_storage_target_of_format_in_general(
        &device,
        width,
        height,
        TextureFormat::Rgba8Unorm,
    );
    converter
        .prepare_buffer_to_image(
            &source,
            SourceLayoutInfo::two_plane_420_starting_at(
                0,
                row_bytes,
                row_bytes,
                row_bytes * height,
            ),
            &output_texture,
            &info,
            TransferId::Bt709,
        )
        .expect("prepare")
        .dispatch(1, 1, 1)
        .expect("dispatch");
    let readback = VulkanTextureReadback::new(
        &device,
        &TextureReadbackDescriptor {
            label: "p010-to-rgba8-test-readback",
            format: TextureFormat::Rgba8Unorm,
            width,
            height,
        },
    )
    .expect("readback handle");
    let ticket = readback
        .submit(&output_texture, TextureSourceLayout::General)
        .expect("readback submit");
    let texels = readback
        .wait_and_read(ticket, u64::MAX)
        .expect("readback wait")
        .to_vec();
    for (column, code) in luma_codes.iter().enumerate() {
        let expected = if *code < 64 { 0 } else { 255 };
        assert_eq!(
            &texels[column * 4..column * 4 + 3],
            &[expected; 3],
            "column {column} (code {code})"
        );
    }
}

/// A destination texture of another format than the kernel writes is
/// refused before anything is bound: an RGBA16F-writing converter handed
/// an RGBA8 texture, and an RGBA8-writing one handed an RGBA16F texture.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_destination_texture_other_than_the_kernel_writes_is_refused() {
    let Some(device) = try_device() else { return };
    let (width, height) = (16u32, 4u32);
    let row_bytes = width * 2;
    let byte_len = (row_bytes * height * 3 / 2) as usize;
    let source = host_visible_storage_buffer_holding(&device, byte_len, &[]);
    let info = ResolvedColorInfo {
        primaries: PrimariesId::Bt709,
        transfer: TransferId::Bt709,
        matrix: MatrixId::Bt709,
        range: RangeId::Limited,
    };
    for (dst, texture_format) in [
        (PixelFormat::Rgba16Float, TextureFormat::Rgba8Unorm),
        (PixelFormat::Rgba32, TextureFormat::Rgba16Float),
    ] {
        let converter = VulkanColorConverter::new(&device, PixelFormat::P010VideoRange, dst)
            .expect("converter construction");
        let texture =
            allocate_storage_target_of_format_in_general(&device, width, height, texture_format);
        let Err(refusal) = converter.prepare_buffer_to_image(
            &source,
            SourceLayoutInfo::two_plane_420_starting_at(
                0,
                row_bytes,
                row_bytes,
                row_bytes * height,
            ),
            &texture,
            &info,
            TransferId::Bt709,
        ) else {
            panic!("a destination of another format is refused");
        };
        assert!(
            matches!(&refusal, Error::Configuration(message) if message.contains("the kernel writes")),
            "{refusal}"
        );
    }
}
