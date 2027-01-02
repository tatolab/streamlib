// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

#[cfg(target_os = "linux")]
use super::linux_and_windows::{
    TextureExportCapabilitiesOfTheDevice, derive_texture_cross_process_importability,
};
use super::{
    PublishedThroughAPool, parse_texture_format, parse_texture_usages, refuse_a_depth_mismatch,
    refuse_a_texture_kept_in_the_engine_the_acquire_cannot_take,
    texture_format_and_usage_of_the_wire,
};
use crate::core::context::TextureCrossProcessImportability;
use crate::core::rhi::{
    PixelFormat, TextureFormat, TextureShape, TextureUsages, texture_usages_to_wire,
};

#[test]
fn parse_pixel_format_accepts_common_aliases() {
    assert_eq!(
        PixelFormat::parse_wire_name("bgra"),
        Ok(PixelFormat::Bgra32)
    );
    assert_eq!(
        PixelFormat::parse_wire_name("BGRA32"),
        Ok(PixelFormat::Bgra32)
    );
    assert_eq!(
        PixelFormat::parse_wire_name("nv12"),
        Ok(PixelFormat::Nv12VideoRange)
    );
    assert_eq!(
        PixelFormat::parse_wire_name("nv12_full_range"),
        Ok(PixelFormat::Nv12FullRange)
    );
    assert_eq!(
        PixelFormat::parse_wire_name("gray8"),
        Ok(PixelFormat::Gray8)
    );
}

#[test]
fn parse_pixel_format_rejects_unknown() {
    assert!(PixelFormat::parse_wire_name("xyz").is_err());
}
#[test]
fn parse_texture_format_roundtrips_known_variants() {
    assert_eq!(
        parse_texture_format("bgra8_unorm"),
        Ok(TextureFormat::Bgra8Unorm)
    );
    assert_eq!(
        parse_texture_format("RGBA16_FLOAT"),
        Ok(TextureFormat::Rgba16Float)
    );
    assert_eq!(parse_texture_format("nv12"), Ok(TextureFormat::Nv12));
    assert!(parse_texture_format("xyz").is_err());
}

#[test]
fn parse_texture_usages_combines_tokens_and_implies_both_copy_bits() {
    let usage = parse_texture_usages(&["texture_binding".to_string()]).expect("known tokens");
    assert!(usage.contains(TextureUsages::TEXTURE_BINDING));
    assert!(
        usage.contains(TextureUsages::COPY_SRC | TextureUsages::COPY_DST),
        "one spelled token is enough: the CPU doors copy both ways, so a texture an author \
             acquired can always take them"
    );
    assert!(!usage.contains(TextureUsages::STORAGE_BINDING));

    let spelled_out = parse_texture_usages(&[
        "texture_binding".to_string(),
        "copy_src".to_string(),
        "copy_dst".to_string(),
    ])
    .expect("known tokens");
    assert_eq!(
        usage, spelled_out,
        "spelling the copy tokens must reach the same mask the implication does"
    );
}

#[test]
fn parse_texture_usages_rejects_empty_and_unknown() {
    assert!(
        parse_texture_usages(&[]).is_err(),
        "the implication rides a spelled usage; it never conjures a mask from nothing"
    );
    assert!(parse_texture_usages(&["bogus".to_string()]).is_err());
}

/// The implication reaches the caller's own echo: an author who asked
/// for one usage is told the three the texture actually carries, so the
/// door that later refuses on a missing copy bit is refusing about the
/// same mask the acquire reported.
#[test]
fn the_implied_copy_bits_echo_back_on_the_wire() {
    let usage = parse_texture_usages(&["texture_binding".to_string()]).expect("known tokens");
    assert_eq!(
        texture_usages_to_wire(usage),
        vec![
            "copy_src".to_string(),
            "copy_dst".to_string(),
            "texture_binding".to_string()
        ]
    );
}

#[cfg(target_os = "linux")]
const A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER: TextureExportCapabilitiesOfTheDevice =
    TextureExportCapabilitiesOfTheDevice {
        exports_dma_buf: true,
        has_a_render_target_modifier_for_the_format: true,
        has_the_opaque_handle_image_pool: true,
        exports_the_request_as_an_opaque_handle_image: true,
    };

#[cfg(target_os = "linux")]
const A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER: TextureExportCapabilitiesOfTheDevice =
    TextureExportCapabilitiesOfTheDevice {
        exports_dma_buf: true,
        has_a_render_target_modifier_for_the_format: false,
        has_the_opaque_handle_image_pool: true,
        exports_the_request_as_an_opaque_handle_image: true,
    };

/// The software device builds no DMA-BUF pool and takes no EGL modifier
/// table; it does build its OPAQUE_FD image pool.
#[cfg(target_os = "linux")]
const THE_SOFTWARE_DEVICE: TextureExportCapabilitiesOfTheDevice =
    TextureExportCapabilitiesOfTheDevice {
        exports_dma_buf: false,
        has_a_render_target_modifier_for_the_format: false,
        has_the_opaque_handle_image_pool: true,
        exports_the_request_as_an_opaque_handle_image: true,
    };

/// Implying both copy bits must not move any request off the flavor it
/// takes today: the OPAQUE_FD fixed usage set already contains them, and
/// the render-attachment branch answers before usage is weighed.
#[cfg(target_os = "linux")]
#[test]
fn the_implied_copy_bits_leave_every_flavor_derivation_where_it_was() {
    let implied = parse_texture_usages(&["texture_binding".to_string()]).expect("known tokens");
    assert_eq!(
        derive_texture_cross_process_importability(
            TextureFormat::Rgba8Unorm,
            implied,
            1,
            TextureShape::Flat,
            A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER
        ),
        TextureCrossProcessImportability::OpaqueHandle,
    );

    let implied_render_attachment =
        parse_texture_usages(&["render_attachment".to_string()]).expect("known tokens");
    assert_eq!(
        derive_texture_cross_process_importability(
            TextureFormat::Rgba8Unorm,
            implied_render_attachment,
            1,
            TextureShape::Flat,
            A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER
        ),
        TextureCrossProcessImportability::RenderTargetDmaBuf,
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_render_attachment_request_takes_the_modifier_flavor_when_the_probe_has_one() {
    let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    assert_eq!(
        derive_texture_cross_process_importability(
            TextureFormat::Rgba8Unorm,
            usage,
            1,
            TextureShape::Flat,
            A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER
        ),
        TextureCrossProcessImportability::RenderTargetDmaBuf,
    );
}

/// A render attachment of a format the probe found no render-target modifier
/// for crosses as OPAQUE_FD, so a Python node reads it, and stays not
/// importable only where the device cannot export it.
#[cfg(target_os = "linux")]
#[test]
fn a_render_attachment_request_without_a_modifier_crosses_as_opaque_handle() {
    let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    for format in [TextureFormat::Rgba16Float, TextureFormat::Rgba8Unorm] {
        assert_eq!(
            derive_texture_cross_process_importability(
                format,
                usage,
                1,
                TextureShape::Flat,
                A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER
            ),
            TextureCrossProcessImportability::OpaqueHandle,
            "{format:?}",
        );
    }
    for device_that_cannot in [
        TextureExportCapabilitiesOfTheDevice {
            exports_the_request_as_an_opaque_handle_image: false,
            ..A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER
        },
        TextureExportCapabilitiesOfTheDevice {
            has_the_opaque_handle_image_pool: false,
            ..A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER
        },
    ] {
        assert_eq!(
            derive_texture_cross_process_importability(
                TextureFormat::Rgba16Float,
                usage,
                1,
                TextureShape::Flat,
                device_that_cannot
            ),
            TextureCrossProcessImportability::NotImportable,
        );
    }
}

/// A float picture a node draws, as Scene Render's `scene_linear`, crosses to
/// the next node as OPAQUE_FD even where EGL offers a render-target modifier
/// for it, as NVIDIA's does for `rgba16_float`, so CUDA maps it and a Python
/// node reads it; only a viewer's display is handed it as a DMA-BUF copy.
#[cfg(target_os = "linux")]
#[test]
fn a_float_render_attachment_crosses_as_opaque_handle_even_with_a_modifier() {
    let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    for format in [
        TextureFormat::Rgba16Float,
        TextureFormat::Rgba32Float,
        TextureFormat::R16Float,
    ] {
        assert_eq!(
            derive_texture_cross_process_importability(
                format,
                usage,
                1,
                TextureShape::Flat,
                A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER
            ),
            TextureCrossProcessImportability::OpaqueHandle,
            "{format:?}",
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_multi_plane_format_never_takes_the_modifier_flavor() {
    let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    assert_eq!(
        derive_texture_cross_process_importability(
            TextureFormat::Nv12,
            usage,
            1,
            TextureShape::Flat,
            A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER
        ),
        TextureCrossProcessImportability::NotImportable,
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_device_without_the_opaque_handle_pool_falls_back_to_not_importable() {
    let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING;
    for device_without_the_pool in [
        TextureExportCapabilitiesOfTheDevice {
            has_the_opaque_handle_image_pool: false,
            ..A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER
        },
        TextureExportCapabilitiesOfTheDevice {
            has_the_opaque_handle_image_pool: false,
            ..THE_SOFTWARE_DEVICE
        },
    ] {
        assert_eq!(
            derive_texture_cross_process_importability(
                TextureFormat::Rgba8Unorm,
                usage,
                1,
                TextureShape::Flat,
                device_without_the_pool
            ),
            TextureCrossProcessImportability::NotImportable,
        );
    }
}

/// OPAQUE_FD is offered only where the device reports the request
/// exportable that way; a device that does not leaves the request not
/// importable, which the acquisition refuses by name where DMA-BUF is absent.
#[cfg(target_os = "linux")]
#[test]
fn a_request_the_device_cannot_export_as_opaque_handle_is_not_importable() {
    let render_target_usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    let cuda_usage = TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING;
    for (device_that_cannot_export_the_request, usage) in [
        (
            TextureExportCapabilitiesOfTheDevice {
                exports_the_request_as_an_opaque_handle_image: false,
                ..THE_SOFTWARE_DEVICE
            },
            render_target_usage,
        ),
        (
            TextureExportCapabilitiesOfTheDevice {
                exports_the_request_as_an_opaque_handle_image: false,
                ..THE_SOFTWARE_DEVICE
            },
            cuda_usage,
        ),
        (
            TextureExportCapabilitiesOfTheDevice {
                exports_the_request_as_an_opaque_handle_image: false,
                ..A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER
            },
            cuda_usage,
        ),
    ] {
        assert_eq!(
            derive_texture_cross_process_importability(
                TextureFormat::Rgba8Unorm,
                usage,
                1,
                TextureShape::Flat,
                device_that_cannot_export_the_request
            ),
            TextureCrossProcessImportability::NotImportable,
            "{usage:?} on {device_that_cannot_export_the_request:?}",
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_cuda_mappable_format_within_the_fixed_usage_set_takes_opaque_handle() {
    let usage = TextureUsages::TEXTURE_BINDING
        | TextureUsages::STORAGE_BINDING
        | TextureUsages::COPY_SRC
        | TextureUsages::COPY_DST;
    for format in [
        TextureFormat::Rgba8Unorm,
        TextureFormat::Rgba16Float,
        TextureFormat::Rgba32Float,
    ] {
        assert_eq!(
            derive_texture_cross_process_importability(
                format,
                usage,
                1,
                TextureShape::Flat,
                A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER
            ),
            TextureCrossProcessImportability::OpaqueHandle,
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_format_cuda_cannot_map_stays_not_importable_without_render_attachment_where_dma_buf_exports() {
    for format in [
        TextureFormat::Bgra8Unorm,
        TextureFormat::Bgra8UnormSrgb,
        TextureFormat::Rgba8UnormSrgb,
        TextureFormat::Nv12,
    ] {
        assert_eq!(
            derive_texture_cross_process_importability(
                format,
                TextureUsages::TEXTURE_BINDING,
                1,
                TextureShape::Flat,
                A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER
            ),
            TextureCrossProcessImportability::NotImportable,
        );
    }
}

/// Where the device exports no DMA-BUF, OPAQUE_FD is the one flavor that
/// crosses a process, so every single-plane request takes it — a render
/// target and a format CUDA cannot map alike. A multi-plane format ships
/// one fd against N plane offsets, which no import rebuilds.
#[cfg(target_os = "linux")]
#[test]
fn on_a_device_without_dma_buf_every_single_plane_request_takes_opaque_handle() {
    let render_target_usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    let sampled_usage = TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING;
    for format in [
        TextureFormat::Rgba8Unorm,
        TextureFormat::Rgba8UnormSrgb,
        TextureFormat::Bgra8Unorm,
        TextureFormat::Bgra8UnormSrgb,
        TextureFormat::Rgba16Float,
        TextureFormat::Rgba32Float,
    ] {
        for usage in [render_target_usage, sampled_usage] {
            assert_eq!(
                derive_texture_cross_process_importability(
                    format,
                    usage,
                    1,
                    TextureShape::Flat,
                    THE_SOFTWARE_DEVICE
                ),
                TextureCrossProcessImportability::OpaqueHandle,
                "{format:?} with {usage:?} on a device without DMA-BUF",
            );
        }
    }
    for usage in [render_target_usage, sampled_usage] {
        assert_eq!(
            derive_texture_cross_process_importability(
                TextureFormat::Nv12,
                usage,
                1,
                TextureShape::Flat,
                THE_SOFTWARE_DEVICE
            ),
            TextureCrossProcessImportability::NotImportable,
        );
    }
}

#[test]
fn texture_usages_to_wire_is_stable_order() {
    let usage =
        TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC | TextureUsages::TEXTURE_BINDING;
    assert_eq!(
        texture_usages_to_wire(usage),
        vec![
            "copy_src".to_string(),
            "texture_binding".to_string(),
            "storage_binding".to_string()
        ]
    );
}

#[test]
fn a_depth_texture_is_asked_for_by_its_format_and_depth_attachment_usage() {
    assert_eq!(
        parse_texture_format("depth32_float"),
        Ok(TextureFormat::Depth32Float)
    );
    let usage = parse_texture_usages(&["depth_attachment".to_string()]).unwrap();
    assert_eq!(
        usage,
        TextureUsages::DEPTH_ATTACHMENT | TextureUsages::COPY_SRC | TextureUsages::COPY_DST
    );
    assert!(texture_usages_to_wire(usage).contains(&"depth_attachment".to_string()));
    assert_eq!(
        refuse_a_depth_mismatch(
            TextureFormat::Depth32Float,
            usage,
            PublishedThroughAPool::NeverPublished
        ),
        Ok(())
    );
}

#[test]
fn a_texture_whose_format_and_usage_disagree_about_depth_is_refused() {
    let depth_attachment = TextureUsages::DEPTH_ATTACHMENT | TextureUsages::COPY_SRC;
    let message = refuse_a_depth_mismatch(
        TextureFormat::Rgba8Unorm,
        depth_attachment,
        PublishedThroughAPool::NeverPublished,
    )
    .expect_err("a color format as a depth attachment");
    assert!(
        message.contains("cannot be a depth attachment"),
        "{message}"
    );

    for usage_a_depth_texture_cannot_take in [
        TextureUsages::TEXTURE_BINDING,
        depth_attachment | TextureUsages::TEXTURE_BINDING,
        depth_attachment | TextureUsages::RENDER_ATTACHMENT,
        depth_attachment | TextureUsages::STORAGE_BINDING,
    ] {
        let message = refuse_a_depth_mismatch(
            TextureFormat::Depth32Float,
            usage_a_depth_texture_cannot_take,
            PublishedThroughAPool::NeverPublished,
        )
        .expect_err("a depth texture asked for a usage it cannot take");
        assert!(
            message.contains("takes depth_attachment and nothing else"),
            "{message}"
        );
    }

    let message = refuse_a_depth_mismatch(
        TextureFormat::Depth32Float,
        depth_attachment,
        PublishedThroughAPool::Published,
    )
    .expect_err("a depth texture from a node output pool");
    assert!(message.contains("not a node output pool"), "{message}");

    assert_eq!(
        refuse_a_depth_mismatch(
            TextureFormat::Rgba8Unorm,
            TextureUsages::RENDER_ATTACHMENT,
            PublishedThroughAPool::Published
        ),
        Ok(()),
        "a color texture is not the depth rule's business"
    );
}

#[test]
fn a_block_compressed_texture_comes_from_no_node_output_pool() {
    let asked = |published| {
        texture_format_and_usage_of_the_wire(
            "bc7_unorm",
            &["texture_binding".to_string()],
            published,
        )
    };
    let message = asked(PublishedThroughAPool::Published).expect_err("a published texture");
    assert!(message.contains("not a node output pool"), "{message}");
    assert!(asked(PublishedThroughAPool::NeverPublished).is_ok());
}

/// A depth texture never crosses to another process, so it is device-local
/// on every device, whatever the device could export.
#[cfg(target_os = "linux")]
#[test]
fn a_depth_texture_is_not_importable_on_any_device() {
    let usage = TextureUsages::DEPTH_ATTACHMENT;
    for device in [
        A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER,
        A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER,
        THE_SOFTWARE_DEVICE,
    ] {
        assert_eq!(
            derive_texture_cross_process_importability(
                TextureFormat::Depth32Float,
                usage,
                1,
                TextureShape::Flat,
                device
            ),
            TextureCrossProcessImportability::NotImportable,
        );
    }
}

/// Only the parent's draws read shading rates, so they are device-local on
/// every device: no exportable image holds them.
#[cfg(target_os = "linux")]
#[test]
fn a_texture_of_shading_rates_is_not_importable_on_any_device() {
    let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::SHADING_RATE;
    for device in [
        A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER,
        A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER,
        THE_SOFTWARE_DEVICE,
    ] {
        assert_eq!(
            derive_texture_cross_process_importability(
                TextureFormat::R8Unorm,
                usage,
                1,
                TextureShape::Flat,
                device
            ),
            TextureCrossProcessImportability::NotImportable,
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_mip_chained_texture_is_not_importable_on_any_device() {
    let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT;
    for device in [
        A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER,
        A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER,
        THE_SOFTWARE_DEVICE,
    ] {
        assert_eq!(
            derive_texture_cross_process_importability(
                TextureFormat::Rgba8Unorm,
                usage,
                9,
                TextureShape::Flat,
                device
            ),
            TextureCrossProcessImportability::NotImportable,
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_mip_chained_texture_is_no_iosurface_even_where_metal_interop_serves_one() {
    assert_eq!(
        super::macos::derive_texture_cross_process_importability(
            TextureFormat::Rgba8Unorm,
            1,
            TextureShape::Flat,
            true
        ),
        TextureCrossProcessImportability::IOSurface,
    );
    assert_eq!(
        super::macos::derive_texture_cross_process_importability(
            TextureFormat::Rgba8Unorm,
            9,
            TextureShape::Flat,
            true
        ),
        TextureCrossProcessImportability::NotImportable,
    );
}

#[test]
fn an_acquire_naming_no_mip_level_count_takes_one_level() {
    assert_eq!(
        refuse_a_texture_kept_in_the_engine_the_acquire_cannot_take(
            None,
            TextureShape::Flat,
            false
        ),
        Ok(1)
    );
    assert_eq!(
        refuse_a_texture_kept_in_the_engine_the_acquire_cannot_take(None, TextureShape::Flat, true),
        Ok(1)
    );
    assert_eq!(
        refuse_a_texture_kept_in_the_engine_the_acquire_cannot_take(
            Some(7),
            TextureShape::Flat,
            false
        ),
        Ok(7)
    );
}

#[test]
fn an_acquire_of_no_mip_levels_or_of_a_chain_from_a_node_output_pool_is_refused() {
    let none_at_all = refuse_a_texture_kept_in_the_engine_the_acquire_cannot_take(
        Some(0),
        TextureShape::Flat,
        false,
    )
    .expect_err("no levels at all");
    assert!(
        none_at_all.contains("mip_level_count is 0"),
        "{none_at_all}"
    );
    let from_a_pool = refuse_a_texture_kept_in_the_engine_the_acquire_cannot_take(
        Some(4),
        TextureShape::Flat,
        true,
    )
    .expect_err("a chain from a node output pool");
    assert!(
        from_a_pool.contains("not a node output pool"),
        "{from_a_pool}"
    );
}

#[test]
fn a_cube_comes_from_acquire_texture_and_never_from_a_node_output_pool() {
    assert_eq!(
        refuse_a_texture_kept_in_the_engine_the_acquire_cannot_take(
            Some(7),
            TextureShape::Cube,
            false
        ),
        Ok(7)
    );
    let from_a_pool =
        refuse_a_texture_kept_in_the_engine_the_acquire_cannot_take(None, TextureShape::Cube, true)
            .expect_err("a cube from a node output pool");
    assert!(
        from_a_pool.contains("cube") && from_a_pool.contains("not a node output pool"),
        "{from_a_pool}"
    );
}

/// A cube never crosses: only the parent's kernels render into its faces
/// and sample it, so no device takes it as an exportable flavor.
#[cfg(target_os = "linux")]
#[test]
fn a_cube_stays_not_importable_on_every_device() {
    let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    for device in [
        A_DMA_BUF_DEVICE_WITH_A_RENDER_TARGET_MODIFIER,
        A_DMA_BUF_DEVICE_WITHOUT_A_RENDER_TARGET_MODIFIER,
        THE_SOFTWARE_DEVICE,
    ] {
        assert_eq!(
            derive_texture_cross_process_importability(
                TextureFormat::Rgba16Float,
                usage,
                1,
                TextureShape::Cube,
                device
            ),
            TextureCrossProcessImportability::NotImportable,
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_cube_is_no_iosurface_even_where_metal_interop_serves_one() {
    assert_eq!(
        super::macos::derive_texture_cross_process_importability(
            TextureFormat::Rgba16Float,
            1,
            TextureShape::Cube,
            true
        ),
        TextureCrossProcessImportability::NotImportable,
    );
}
