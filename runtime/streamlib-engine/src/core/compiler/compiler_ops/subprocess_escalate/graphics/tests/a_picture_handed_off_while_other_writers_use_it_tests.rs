// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The engine's other writers of a picture a batch of draws handed off at its
//! submit, while the GPU is held back from drawing it: a copy out of it, a copy
//! into it and a fill of its mip chain each submit on the one queue the batch
//! went to, behind the batch, and answer only once their own submission, and so
//! the batch, has completed. None reads the picture before the batch drew it or
//! writes it before the batch did, and none needs the picture's completion
//! timeline to know when.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::{
    HELD_BACK_FOR, drawing_into, kernels_drawing_frames, picture_whose_writes_signal,
    red_of_every_pixel,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate::pass_lists::one_pass_lists_for_tests::{
    a_copy_of, a_mip_chain_fill_of,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// A `SIDE`² color texture registered under `surface_id` with no completion
/// timeline, as a picture another node copies into or out of.
fn plain_picture(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let picture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                    TextureUsages::RENDER_ATTACHMENT
                        | TextureUsages::TEXTURE_BINDING
                        | TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST,
                ),
            )?;
            full.register_texture(surface_id, picture.texture().clone());
            Ok(picture)
        })
        .expect("a plain picture")
}

/// A `SIDE`² color texture of `mip_level_count` levels a copy may land in,
/// registered under `surface_id` with a completion timeline, so a batch
/// drawing its first level hands it off at its submit.
fn picture_whose_writes_signal_taking_copies(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
    mip_level_count: u32,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let picture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(
                        TextureUsages::RENDER_ATTACHMENT
                            | TextureUsages::TEXTURE_BINDING
                            | TextureUsages::COPY_SRC
                            | TextureUsages::COPY_DST,
                    )
                    .with_mip_level_count(mip_level_count),
            )?;
            let completion_timeline = Arc::new(HostVulkanTimelineSemaphore::new(
                full.host_vulkan_device_arc()?.device(),
                0,
            )?);
            full.register_texture_with_completion_timeline(
                surface_id,
                picture.texture().clone(),
                Some(completion_timeline),
            );
            Ok(picture)
        })
        .expect("a picture whose writes signal a completion timeline")
}

/// Run `op` on a thread while the GPU is held back from the batch `held_draw`
/// submits first: the batch is answered at its submit, and whether `op` had
/// answered by the time the test lets the GPU go is returned with its answer.
fn while_a_batch_is_held_back(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    held_draw: DrawRequest,
    op: EscalateRequest,
) -> (bool, EscalateResponse) {
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    std::thread::scope(|scope| {
        // Dropped before the scope joins the op's thread, a panic included.
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let held = draw(sandbox, registry, held_draw);
        assert!(matches!(held, EscalateResponse::Ok(_)), "{held:?}");
        let answering = scope.spawn(|| {
            handle_escalate_op(
                sandbox,
                &EscalateHandleRegistry::new(),
                &WhatAHelperPlacedNodeReaches::default(),
                op,
            )
            .expect("must produce a response")
        });
        let held_since = Instant::now();
        while !answering.is_finished() && held_since.elapsed() < HELD_BACK_FOR {
            std::thread::sleep(Duration::from_millis(5));
        }
        let answered_while_held = answering.is_finished();
        gpu.let_go();
        let answer = answering.join().expect("the op's thread");
        // An op refused before it reached the queue leaves the batch running.
        gpu.drain();
        (answered_while_held, answer)
    })
}

fn copy(source_surface_id: &str, destination_surface_id: &str) -> EscalateRequest {
    a_copy_of("copy", source_surface_id, destination_surface_id)
}

/// A copy out of a picture whose batch is held back reads what the batch draws:
/// it answers only once the GPU is let go, and its destination holds the new
/// frame in every pixel.
#[test]
fn a_copy_out_of_a_picture_handed_off_at_its_submit_reads_what_the_batch_drew() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "copied-out-of");
    let copied_into = plain_picture(&sandbox, "copied-into");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1, 2]);
    assert!(matches!(
        draw(
            &sandbox,
            &registry,
            drawing_into("frame-1", &frames[0], "copied-out-of")
        ),
        EscalateResponse::Ok(_)
    ));

    let (answered_while_held, answer) = while_a_batch_is_held_back(
        &sandbox,
        &registry,
        drawing_into("frame-2", &frames[1], "copied-out-of"),
        copy("copied-out-of", "copied-into"),
    );
    assert!(matches!(answer, EscalateResponse::Ok(_)), "{answer:?}");
    assert!(
        !answered_while_held,
        "the copy answered while the batch drawing what it copies was held back"
    );
    // A copy leaves a destination nothing had written in GENERAL.
    let pixels_not_frame_2 = every_pixel_of_a_texture_in(
        &sandbox,
        copied_into.texture(),
        SIDE,
        crate::core::rhi::TextureSourceLayout::General,
    )
    .as_chunks::<4>()
    .0
    .iter()
    .filter(|pixel| pixel[0] != 2)
    .count();
    assert_eq!(
        pixels_not_frame_2, 0,
        "{pixels_not_frame_2} pixels copied are not frame 2: the copy read the picture before \
         its batch drew it"
    );
}

/// A copy into a picture whose batch is held back is answered at its submit,
/// as the batch is, and lands after the batch's write: once let go, the
/// picture holds what was copied, not what the batch drew.
#[test]
fn a_copy_into_a_picture_handed_off_at_its_submit_lands_after_the_batchs_write() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let picture = picture_whose_writes_signal_taking_copies(&sandbox, "copied-over", 1);
    let _copied_from = plain_picture(&sandbox, "copied-from");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[2, 3]);
    assert!(matches!(
        draw(
            &sandbox,
            &registry,
            drawing_into("frame-3", &frames[1], "copied-from")
        ),
        EscalateResponse::Ok(_)
    ));

    let (answered_while_held, answer) = while_a_batch_is_held_back(
        &sandbox,
        &registry,
        drawing_into("frame-2", &frames[0], "copied-over"),
        copy("copied-from", "copied-over"),
    );
    assert!(matches!(answer, EscalateResponse::Ok(_)), "{answer:?}");
    assert!(
        answered_while_held,
        "the copy into a picture with a completion timeline waited on the GPU"
    );
    let pixels_not_frame_3 = red_of_every_pixel(&sandbox, picture.texture())
        .iter()
        .filter(|&&red| red != 3)
        .count();
    assert_eq!(
        pixels_not_frame_3, 0,
        "{pixels_not_frame_3} pixels are not the copied frame 3: the batch's write landed over \
         the copy"
    );
}

/// A fill of the mip chain of a picture whose first level a held-back batch
/// draws is answered at its submit, as the batch is: the queue orders the fill
/// after the draw, and the chain's readers after the fill.
#[test]
fn a_mip_chain_fill_of_a_picture_handed_off_at_its_submit_is_answered_at_its_submit() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let _picture = picture_whose_writes_signal_taking_copies(&sandbox, "mip-chain-filled", 3);
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[2]);

    let (answered_while_held, answer) = while_a_batch_is_held_back(
        &sandbox,
        &registry,
        drawing_into("frame-2", &frames[0], "mip-chain-filled"),
        a_mip_chain_fill_of("fill", "mip-chain-filled"),
    );
    assert!(matches!(answer, EscalateResponse::Ok(_)), "{answer:?}");
    assert!(
        answered_while_held,
        "the fill of a picture with a completion timeline waited on the GPU"
    );
}
