// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A draw reading the rate it shades each tile of its picture at from a
//! texture: a block of pixels shaded once holds one color, and a texture that
//! holds no rate for some tile is refused on every device.

use super::*;
use crate::core::context::PooledTextureHandle;
use crate::core::rhi::{PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE, TextureDescriptor};
use crate::host_rhi::HostGpuDeviceExt;

const SIDE: u32 = 64;
const TILES_ACROSS: u32 = SIDE / PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE;

/// Writes the rate of two by two pixels into the left half's texels and of
/// every pixel into the right half's.
const COARSE_ON_THE_LEFT_FRAGMENT_SLANG: &str = "\
float4 main(float4 position : SV_Position) : SV_Target {
    return float4(position.x < 2.0 ? 5.0 / 255.0 : 0.0, 0.0, 0.0, 1.0);
}
";

/// Draws where each pixel was shaded: its own center, or its block's.
const WHERE_IT_WAS_SHADED_FRAGMENT_SLANG: &str = "\
float4 main(float4 position : SV_Position) : SV_Target {
    return float4(floor(position.xy) / 255.0, 0.0, 1.0);
}
";

/// A texture of `side` texels square holding shading rates, registered under
/// `surface_id`.
fn registered_rates(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
    side: u32,
) -> PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let rates = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(side, side, TextureFormat::R8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::SHADING_RATE),
            )?;
            full.register_texture(surface_id, rates.texture().clone());
            Ok(rates)
        })
        .expect("a texture of shading rates")
}

fn kernel_drawing_where_it_was_shaded(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
) -> String {
    register_graphics_kernel_or_panic(
        sandbox,
        registry,
        register_from_slang("where-it-was-shaded", WHERE_IT_WAS_SHADED_FRAGMENT_SLANG),
    )
    .handle_id
}

/// Where the rates say two by two, each block of four pixels holds one color,
/// and where they say one, each pixel its own. A device that serves no rates
/// shades every pixel.
#[test]
#[allow(
    clippy::disallowed_macros,
    reason = "the test prints its skip reason for whoever reads the run"
)]
fn a_block_of_pixels_shaded_once_holds_one_color() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_block_of_pixels_shaded_once: no GPU, skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let mut choose = register_from_slang("rates", COARSE_ON_THE_LEFT_FRAGMENT_SLANG);
    choose.pipeline_state.attachment_color_formats = vec!["r8_unorm".to_string()];
    let chooses_the_rates =
        register_graphics_kernel_or_panic(&sandbox, &registry, choose).handle_id;
    let shaded = kernel_drawing_where_it_was_shaded(&sandbox, &registry);
    let held = registered_color_and_depth_targets(&sandbox, "rated-color", "unused", SIDE, SIDE);
    let rates = registered_rates(&sandbox, "rates", TILES_ACROSS);

    let mut choosing = make_run_req("rated", &chooses_the_rates, "rates");
    (choosing.extent_width, choosing.extent_height) = (TILES_ACROSS, TILES_ACROSS);
    let mut drawing = make_run_req("rated", &shaded, "rated-color");
    (drawing.extent_width, drawing.extent_height) = (SIDE, SIDE);
    drawing.shading_rates = Some("rates".to_string());
    let answer = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of("rated", vec![choosing, drawing]),
    );
    assert!(
        matches!(answer, Some(EscalateResponse::Ok(_))),
        "{answer:?}"
    );

    let serves_rates = sandbox
        .host_inner()
        .device()
        .vulkan_device()
        .shades_tiles_at_rates_of_their_own();
    let pixels = every_pixel_of(&sandbox, held.0.texture(), SIDE);
    let color_at = |x: u32, y: u32| {
        let first = ((y * SIDE + x) * 4) as usize;
        [pixels[first], pixels[first + 1]]
    };
    for y in 0..SIDE {
        for x in 0..SIDE {
            if serves_rates && x < SIDE / 2 {
                let block = (x / 2 * 2, y / 2 * 2);
                let shaded_at = color_at(x, y);
                assert_eq!(shaded_at, color_at(block.0, block.1), "block at {block:?}");
                // Somewhere within its own block, so no coarser than asked for.
                let within = [shaded_at[0] as u32 / 2 * 2, shaded_at[1] as u32 / 2 * 2];
                assert_eq!(within, [block.0, block.1], "block at {block:?}");
            } else {
                assert_eq!(color_at(x, y), [x as u8, y as u8], "pixel {x}, {y}");
            }
        }
    }
    drop((held, rates));
}

/// Fail-without-fix: bind a texture that holds no rate for the last tiles, and
/// a device reads past it or shades them at a rate nobody chose.
#[test]
#[allow(
    clippy::disallowed_macros,
    reason = "the test prints its skip reason for whoever reads the run"
)]
fn a_texture_holding_no_rate_for_some_tile_or_of_another_format_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_texture_holding_no_rate_for_some_tile: no GPU, skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let shaded = kernel_drawing_where_it_was_shaded(&sandbox, &registry);
    let held = registered_color_and_depth_targets(&sandbox, "ruled-color", "unused", SIDE, SIDE);
    let other = registered_color_and_depth_targets(&sandbox, "not-rates", "unused-too", SIDE, SIDE);
    let few = registered_rates(&sandbox, "few-rates", TILES_ACROSS - 1);
    for surface_id in ["few-rates", "not-rates"] {
        let mut run = make_run_req("ruled", &shaded, "ruled-color");
        (run.extent_width, run.extent_height) = (SIDE, SIDE);
        run.shading_rates = Some(surface_id.to_string());
        let message = refusal_message(draw(&sandbox, &registry, run));
        assert!(
            message.contains(surface_id) && message.contains("at least 4x4"),
            "names the texture and what it takes, got: {message}"
        );
    }
    drop((held, other, few));
}

/// Fail-without-fix: an image in three dimensions, or a cube, made to hold
/// shading rates is one Vulkan does not define.
#[test]
fn shading_rates_in_a_volume_or_a_cube_are_refused() {
    let flat = TextureDescriptor::new(4, 4, TextureFormat::R8Unorm)
        .with_usage(TextureUsages::STORAGE_BINDING | TextureUsages::SHADING_RATE);
    assert!(
        flat.refuse_a_mip_level_count_or_shape_the_texture_cannot_have()
            .is_ok()
    );
    for held in [flat.clone().with_volume_depth(2), flat.with_cube_faces()] {
        let refusal = held
            .refuse_a_mip_level_count_or_shape_the_texture_cannot_have()
            .expect_err("rates are of one picture's tiles");
        assert!(refusal.to_string().contains("shading rates"), "{refusal}");
    }
}
