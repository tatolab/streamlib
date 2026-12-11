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
    let (width, height) = (64u32, 4u32);
    let first_code = 400u16;
    let mut p010_bytes = Vec::new();
    for _row in 0..height {
        for column in 0..width {
            p010_bytes.extend_from_slice(&((first_code + column as u16) << 6).to_le_bytes());
        }
    }
    for _row in 0..height / 2 {
        for _pair in 0..width / 2 {
            p010_bytes.extend_from_slice(&(512u16 << 6).to_le_bytes());
            p010_bytes.extend_from_slice(&(512u16 << 6).to_le_bytes());
        }
    }
    let row_bytes = width * 2;
    let source =
        host_visible_storage_buffer_holding(&device, p010_bytes.len(), &[(0, &p010_bytes)]);
    let converter = VulkanColorConverter::new(
        &device,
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
        &device,
        width,
        height,
        TextureFormat::Rgba16Float,
    );
    converter
        .prepare_buffer_to_image(
            &source,
            SourceLayoutInfo::nv12(row_bytes, row_bytes, row_bytes * height),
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
        &device,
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
    for column in 0..width as usize {
        let code = f32::from(first_code) + column as f32;
        let expected = (code - 64.0) / 876.0;
        let texel = &texels[column * 8..column * 8 + 8];
        for channel in 0..3 {
            let value = half_to_f32(u16::from_le_bytes([
                texel[channel * 2],
                texel[channel * 2 + 1],
            ]));
            assert!(
                (value - expected).abs() < 5e-4,
                "column {column} channel {channel}: {value} vs {expected}"
            );
        }
    }
}
