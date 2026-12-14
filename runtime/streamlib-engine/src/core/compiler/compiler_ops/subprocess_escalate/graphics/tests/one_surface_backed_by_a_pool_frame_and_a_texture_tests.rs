// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch whose draw and copy name one surface backed both by a pool frame
//! and by a registered texture: the draw renders into the texture and the
//! copy reads the pool frame, whichever the batch names first.

use super::graphics_draw_batch_tests::seed;
use super::graphics_draw_rendering_and_synchronization_tests::{
    registered_draw_source_and_target, sampled_pass_draw_req,
};
use super::*;
use crate::core::rhi::TextureSourceLayout;

/// What the pool frame holds in every pixel, unlike anything the draw renders.
const POOL_FRAME_RGBA: [u8; 4] = [60, 120, 180, 255];

/// Where a batch's copy runs against its draw.
#[derive(Clone, Copy, Debug)]
enum CopyOrder {
    BeforeTheDraws,
    AfterTheDraws,
}

/// A 64×64 texture of `usage`, registered as `surface_id`.
fn registered_texture(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
    usage: TextureUsages,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let texture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(64, 64, TextureFormat::Rgba8Unorm).with_usage(usage),
            )?;
            full.register_texture(surface_id, texture.texture().clone());
            Ok(texture)
        })
        .expect("a registered texture")
}

/// One batch drawing the inverted seed into a surface backed by a pool frame
/// holding [`POOL_FRAME_RGBA`] and by a registered texture, and copying that
/// surface into another, `order` against the draw: the copy lands the pool
/// frame and the draw lands in the texture.
fn a_draw_and_a_copy_name_one_surface_with_both_backings(order: CopyOrder) {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_and_a_copy_name_one_surface_with_both_backings: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let prefix = format!("both-backings-{order:?}");
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang(
            &format!("{prefix}-invert"),
            INVERT_SAMPLED_INPUT_FRAGMENT_SLANG,
        ),
    )
    .handle_id;
    let source_id = format!("{prefix}-source");
    let held = registered_draw_source_and_target(&sandbox, &source_id, &format!("{prefix}-unused"));
    seed(&sandbox, held.0.texture(), &source_id);

    let (pool_frame_id, pool_frame) = sandbox
        .host_inner()
        .acquire_pixel_buffer(64, 64, PixelFormat::Rgba32)
        .expect("a pool frame");
    pool_frame
        .write_this_plane_from(0, &POOL_FRAME_RGBA.repeat(64 * 64))
        .expect("the pool frame takes its pixels");
    let both_backings_id = pool_frame_id.to_string();
    let drawn = registered_texture(
        &sandbox,
        &both_backings_id,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
    );
    let copied_id = format!("{prefix}-copied");
    let copied = registered_texture(
        &sandbox,
        &copied_id,
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::COPY_SRC,
    );

    let mut request = batch_of(
        &prefix,
        vec![sampled_pass_draw_req(
            "",
            &inverting,
            &source_id,
            &both_backings_id,
        )],
    );
    let copy = EscalateRequestGraphicsBatchCopy {
        source_surface_id: both_backings_id.clone(),
        destination_surface_id: copied_id.clone(),
    };
    if let EscalateRequest::RunGraphicsDrawBatch(batch) = &mut request {
        match order {
            CopyOrder::BeforeTheDraws => batch.copies_before_the_draws.push(copy),
            CopyOrder::AfterTheDraws => batch.copies_after_the_draws.push(copy),
        }
    }
    let response = answered(&sandbox, &registry, request);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "the batch failed: {response:?}"
    );

    let copied_pixels =
        every_pixel_of_a_texture_in(&sandbox, copied.texture(), 64, TextureSourceLayout::General);
    for (pixel_index, pixel) in copied_pixels.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(
            *pixel, POOL_FRAME_RGBA,
            "pixel {pixel_index} of the copy is not the pool frame's: the copy read the \
             surface's texture rather than the pool frame it resolved"
        );
    }
    let drawn_pixels = every_pixel_of(&sandbox, drawn.texture(), 64);
    for (pixel_index, pixel) in drawn_pixels.as_chunks::<4>().0.iter().enumerate() {
        for (channel, (got, want)) in pixel.iter().zip(INVERTED_RGBA).enumerate() {
            assert!(
                got.abs_diff(want) <= 1,
                "pixel {pixel_index} channel {channel} of the drawn texture is {got}, want \
                 {want}: {pixel:?}"
            );
        }
    }
    drop((held, pool_frame, drawn, copied));
}

#[test]
fn a_copy_before_the_draws_reads_the_pool_frame_of_a_surface_the_draw_renders_into() {
    a_draw_and_a_copy_name_one_surface_with_both_backings(CopyOrder::BeforeTheDraws);
}

#[test]
fn a_copy_after_the_draws_reads_the_pool_frame_of_a_surface_the_draw_renders_into() {
    a_draw_and_a_copy_name_one_surface_with_both_backings(CopyOrder::AfterTheDraws);
}
