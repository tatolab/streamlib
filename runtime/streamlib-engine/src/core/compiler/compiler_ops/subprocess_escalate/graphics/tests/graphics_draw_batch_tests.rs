// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch of draws: one recording in which a later pass reads what an
//! earlier one rendered, and the batches refused whole before anything runs.

use super::graphics_draw_rendering_and_synchronisation_tests::{
    inverting_draw_req, registered_draw_source_and_target,
};
use super::*;

/// The seed inverted, then halved: what the second pass of the two-pass
/// batch paints, each channel within one step of unorm8 rounding.
const INVERTED_THEN_HALVED_RGBA: [u8; 4] = [122, 117, 112, 255];

/// A 64×64 texture both passes of a batch can name: the first renders into
/// it and the second samples it.
fn registered_intermediate(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let intermediate = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING),
            )?;
            full.register_texture(surface_id, intermediate.texture().clone());
            Ok(intermediate)
        })
        .expect("an intermediate texture")
}

/// Fill `texture`, registered as `surface_id`, with [`SEED_RGBA`].
fn seed(sandbox: &GpuContextLimitedAccess, texture: &crate::core::rhi::Texture, surface_id: &str) {
    sandbox
        .escalate(|full| {
            let (_pool_id, seed_buffer) = full.acquire_pixel_buffer(64, 64, PixelFormat::Rgba32)?;
            let plane = seed_buffer.buffer_ref().plane_base_address(0);
            unsafe {
                for pixel in 0..(64 * 64) {
                    std::ptr::copy_nonoverlapping(SEED_RGBA.as_ptr(), plane.add(pixel * 4), 4);
                }
            }
            full.copy_pixel_buffer_to_texture(&seed_buffer, texture, surface_id, 64, 64)
        })
        .expect("the source is seeded");
}

/// The layout the engine's record holds for `surface_id`.
fn published_layout(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> streamlib_consumer_rhi::VulkanLayout {
    sandbox
        .escalate(|full| {
            Ok(full
                .resolve_texture_registration_by_surface_id(surface_id, None, 64, 64)?
                .current_layout())
        })
        .expect("the surface still resolves")
}

/// The halving twin of [`inverting_draw_req`], a different kernel.
fn halving_draw_req(
    request_id: &str,
    kernel_id: &str,
    source_surface_id: &str,
    target_surface_id: &str,
) -> DrawRequest {
    inverting_draw_req(request_id, kernel_id, source_surface_id, target_surface_id)
}

/// Two passes in one batch, the second sampling what the first rendered: the
/// second reads the first's pixels, not the cleared or stale contents of the
/// intermediate, so the barrier between the passes inside the one command
/// buffer carried the first pass's writes to the second pass's reads. Each
/// target's layout is published as the recording left it.
#[test]
fn a_later_draw_in_a_batch_reads_what_an_earlier_draw_rendered() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_later_draw_in_a_batch_reads_what_an_earlier_draw_rendered: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-invert", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let halving = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-halve", HALVE_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let (source, target) =
        registered_draw_source_and_target(&sandbox, "batch-source", "batch-target");
    let intermediate = registered_intermediate(&sandbox, "batch-intermediate");
    seed(&sandbox, source.texture(), "batch-source");

    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of(
            "run-two-passes",
            vec![
                inverting_draw_req("", &inverting, "batch-source", "batch-intermediate"),
                halving_draw_req("", &halving, "batch-intermediate", "batch-target"),
            ],
        ),
    )
    .expect("must produce a response");
    match response {
        EscalateResponse::Ok(ok) => assert_eq!(ok.request_id, "run-two-passes"),
        other => panic!("the batch failed: {other:?}"),
    }

    assert_eq!(
        published_layout(&sandbox, "batch-intermediate"),
        streamlib_consumer_rhi::VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        "the intermediate ends the recording sampled by the second pass"
    );
    assert_eq!(
        published_layout(&sandbox, "batch-target"),
        streamlib_consumer_rhi::VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        "the last pass's target ends the recording as its colour attachment"
    );

    let rendered = sandbox
        .escalate(|full| {
            let readback =
                full.create_texture_readback("batch-readback", 64, 64, TextureFormat::Rgba8Unorm)?;
            let ticket = readback.submit(
                target.texture(),
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            Ok(readback.wait_and_read(ticket, 2_000_000_000)?.to_vec())
        })
        .expect("the target reads back");
    for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        for (channel, (got, want)) in pixel.iter().zip(INVERTED_THEN_HALVED_RGBA).enumerate() {
            assert!(
                got.abs_diff(want) <= 1,
                "pixel {pixel_index} channel {channel} is {got}, want {want}: the second pass \
                 must read the first pass's inverted seed: {pixel:?}"
            );
        }
    }
    drop((source, target, intermediate));
}

/// One kernel drawn twice in a batch would have its second draw's bindings
/// staged over the first's before either ran, so the batch is refused by name
/// and nothing is drawn: the target keeps the layout it arrived in.
#[test]
fn a_batch_naming_one_kernel_twice_is_refused_and_draws_nothing() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_batch_naming_one_kernel_twice_is_refused: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-twice", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let held = registered_draw_source_and_target(&sandbox, "twice-source", "twice-target");
    let intermediate = registered_intermediate(&sandbox, "twice-intermediate");
    let target_layout_before = published_layout(&sandbox, "twice-target");

    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of(
            "run-twice",
            vec![
                inverting_draw_req("", &inverting, "twice-source", "twice-intermediate"),
                inverting_draw_req("", &inverting, "twice-intermediate", "twice-target"),
            ],
        ),
    )
    .expect("must produce a response");
    let message = match response {
        EscalateResponse::Err(err) => err.message,
        other => panic!("a batch naming one kernel twice must be refused: {other:?}"),
    };
    assert!(
        message.contains("draw 1 of this batch names the kernel draw 0 already names"),
        "{message}"
    );
    assert_eq!(
        published_layout(&sandbox, "twice-target"),
        target_layout_before,
        "a refused batch draws nothing, so no target's layout moves"
    );
    drop((held, intermediate));
}

/// A batch whose second draw names a binding the shaders do not declare is
/// refused naming that draw, before the first draw records: its target keeps
/// the layout it arrived in.
#[test]
fn a_batch_with_one_bad_draw_is_refused_whole_naming_the_draw() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_batch_with_one_bad_draw_is_refused_whole: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-bad-a", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let halving = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-bad-b", HALVE_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let held = registered_draw_source_and_target(&sandbox, "bad-source", "bad-target");
    let intermediate = registered_intermediate(&sandbox, "bad-intermediate");
    let intermediate_layout_before = published_layout(&sandbox, "bad-intermediate");

    let mut bad = halving_draw_req("", &halving, "bad-intermediate", "bad-target");
    bad.bindings[0].name = "not_a_declared_binding".to_string();
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of(
            "run-bad",
            vec![
                inverting_draw_req("", &inverting, "bad-source", "bad-intermediate"),
                bad,
            ],
        ),
    )
    .expect("must produce a response");
    let message = match response {
        EscalateResponse::Err(err) => err.message,
        other => panic!("a batch with a bad draw must be refused: {other:?}"),
    };
    assert!(
        message.contains("draw 1 of this batch")
            && message.contains("`not_a_declared_binding` is not one this kernel declares"),
        "{message}"
    );
    assert_eq!(
        published_layout(&sandbox, "bad-intermediate"),
        intermediate_layout_before,
        "the first draw never recorded, so its target's layout did not move"
    );
    drop((held, intermediate));
}
