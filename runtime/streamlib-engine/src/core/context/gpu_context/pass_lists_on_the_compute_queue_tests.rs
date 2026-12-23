// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Pass lists of dispatches run beside what the graphics queue is held back
//! from drawing, and after it where they read what it draws. A device with no
//! compute queue beside its graphics queue has nothing here to check.

use super::GpuContext;
use super::one_pass_over_a_surface_test_fixture::OnePassOverASurface;
use crate::core::context::TextureAccessLeft;
use crate::core::rhi::{TextureDescriptor, TextureFormat, TextureUsages};
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_unless_this_machine_has,
};

const SIDE: u32 = 32;
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// The device's context where a compute queue runs beside its graphics queue.
fn a_gpu_with_a_compute_queue() -> Option<GpuContext> {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("pass lists on the compute queue: no GPU — skipping");
        return None;
    };
    let has_one = gpu.device().inner.queues_share_the_resources_both_use();
    if skip_unless_this_machine_has(RigOnlyCapability::AsyncComputeQueue, has_one) {
        return None;
    }
    Some(gpu)
}

/// Register a texture both queues use as `surface_id`, cleared to `color` by a
/// list that completed.
fn register_a_surface_cleared_to(gpu: &GpuContext, surface_id: &str, color: [f32; 4]) {
    let surface = gpu
        .device()
        .create_texture(
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::COPY_SRC,
            ),
        )
        .expect("a texture both queues use");
    gpu.register_texture_left_as(surface_id, surface, TextureAccessLeft::never_written());
    let clearing = OnePassOverASurface::clearing(gpu, surface_id, color);
    clearing.finish(clearing.submit());
}

fn every_texel(texel: [u8; 4]) -> Vec<u8> {
    texel.repeat((SIDE * SIDE) as usize)
}

/// A dispatch over a surface nothing on the graphics queue uses completes
/// while the graphics queue is held back.
///
/// Fail-without-fix: submit it to the graphics queue, or have it wait for
/// every submission before it, and it waits for work that is never let go.
#[test]
fn a_dispatch_completes_while_the_graphics_queue_is_held_back() {
    const DRAWN_SURFACE_ID: &str = "what-the-graphics-queue-is-held-back-from-clearing";
    const READ_SURFACE_ID: &str = "what-a-dispatch-reads-beside-the-graphics-queue";
    let Some(gpu) = a_gpu_with_a_compute_queue() else {
        return;
    };
    register_a_surface_cleared_to(&gpu, DRAWN_SURFACE_ID, BLACK);
    register_a_surface_cleared_to(&gpu, READ_SURFACE_ID, RED);
    let sampling = OnePassOverASurface::sampling(&gpu, READ_SURFACE_ID);
    let clearing = OnePassOverASurface::clearing(&gpu, DRAWN_SURFACE_ID, RED);

    let gate = clearing.a_closed_gate();
    let (cleared, graphics_held_back) = clearing.submit_held_back_behind(&gate);
    sampling.finish(sampling.submit());
    graphics_held_back.let_go();
    clearing.finish(cleared);
    assert_eq!(sampling.sampled_texels(), every_texel([255, 0, 0, 255]));
}

/// A dispatch reading what the graphics queue is held back from drawing runs
/// after it, and reads what it drew.
///
/// Fail-without-fix: have the dispatch wait for nothing, and it reads the
/// black the surface held before.
#[test]
fn a_dispatch_waits_for_the_graphics_queue_to_draw_what_it_reads() {
    const SURFACE_ID: &str = "what-a-dispatch-reads-once-the-graphics-queue-cleared-it";
    let Some(gpu) = a_gpu_with_a_compute_queue() else {
        return;
    };
    register_a_surface_cleared_to(&gpu, SURFACE_ID, BLACK);
    let sampling = OnePassOverASurface::sampling(&gpu, SURFACE_ID);
    let clearing = OnePassOverASurface::clearing(&gpu, SURFACE_ID, RED);

    let gate = clearing.a_closed_gate();
    let (cleared, graphics_held_back) = clearing.submit_held_back_behind(&gate);
    let sampled = sampling.submit();
    graphics_held_back.let_go();
    sampling.finish(sampled);
    clearing.finish(cleared);
    assert_eq!(sampling.sampled_texels(), every_texel([255, 0, 0, 255]));
}

/// A submission outside any pass list, to the graphics queue, runs after the
/// dispatch the compute queue is held back from, and copies out what it drew.
///
/// Fail-without-fix: have the graphics queue wait for nothing, and the copy
/// reads the picture before the dispatch draws it.
#[test]
fn the_graphics_queue_waits_for_the_compute_queue_to_draw_what_it_copies() {
    const SURFACE_ID: &str = "what-a-dispatch-held-back-on-the-compute-queue-reads";
    let Some(gpu) = a_gpu_with_a_compute_queue() else {
        return;
    };
    register_a_surface_cleared_to(&gpu, SURFACE_ID, RED);
    let sampling = OnePassOverASurface::sampling(&gpu, SURFACE_ID);

    let gate = sampling.a_closed_gate();
    let (sampled, compute_held_back) = sampling.submit_held_back_behind(&gate);
    let copied_out =
        sampling.texels_read_back_running_once_submitted(|| compute_held_back.let_go());
    sampling.finish(sampled);
    assert_eq!(copied_out, every_texel([255, 0, 0, 255]));
}
