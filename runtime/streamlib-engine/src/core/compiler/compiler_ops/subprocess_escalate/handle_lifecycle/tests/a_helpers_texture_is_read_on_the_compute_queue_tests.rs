// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A dispatch reading a texture a Python node acquired runs on the compute
//! queue beside the graphics queue, whichever way the texture crosses to the
//! node's process.

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_escalate_op;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateRequest;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestAcquireTexture;
use crate::core::context::gpu_context::one_pass_over_a_surface_test_fixture::OnePassOverASurface;
use crate::core::context::{GpuContext, GpuContextLimitedAccess, TexturePoolDescriptor};
use crate::core::rhi::{TextureFormat, TextureUsages};

const SIDE: u32 = 32;
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// What a model node lands its source in, and what a node draws into.
///
/// Fail-without-fix: make either texture for one queue family alone, and the
/// dispatch falls back to the graphics queue and waits behind what holds it.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_dispatch_reading_a_helpers_texture_completes_while_the_graphics_queue_is_held_back() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a helper's texture on the compute queue: no GPU — skipping");
        return;
    };
    let has_a_compute_queue = gpu.device().inner.queues_share_the_resources_both_use();
    if skip_unless_this_machine_has(RigOnlyCapability::AsyncComputeQueue, has_a_compute_queue) {
        return;
    }
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu.clone());
    let registry = EscalateHandleRegistry::new();
    let drawn = gpu
        .acquire_texture(
            &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
        )
        .expect("a texture the graphics queue is held back from clearing");
    const DRAWN_SURFACE_ID: &str = "cleared-while-a-helpers-texture-is-read";
    gpu.register_texture_left_as(
        DRAWN_SURFACE_ID,
        drawn.texture().clone(),
        crate::core::context::TextureAccessLeft::never_written(),
    );

    for usage in [
        &["texture_binding", "copy_dst"][..],
        &["texture_binding", "copy_dst", "render_attachment"][..],
    ] {
        let surface_id = handle_id_or_refusal_of(handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
            EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
                depth: None,
                mip_level_count: None,
                texture_shape: None,
                request_id: "req-read-on-the-compute-queue".to_owned(),
                width: SIDE,
                height: SIDE,
                format: TextureFormat::Rgba8Unorm.wire_name().to_owned(),
                node_output_pool: None,
                copied_into_by_a_frame_program: false,
                stays_in_the_node: false,
                usage: usage.iter().map(|usage| (*usage).to_owned()).collect(),
            }),
        ))
        .unwrap_or_else(|refusal| panic!("a texture for {usage:?}: {refusal}"));
        let filling = OnePassOverASurface::clearing(&gpu, &surface_id, RED);
        filling.finish(filling.submit());
        let sampling = OnePassOverASurface::sampling(&gpu, &surface_id);
        let clearing = OnePassOverASurface::clearing(&gpu, DRAWN_SURFACE_ID, RED);

        let gate = clearing.a_closed_gate();
        let (cleared, graphics_held_back) = clearing.submit_held_back_behind(&gate);
        sampling.finish(sampling.submit());
        graphics_held_back.let_go();
        clearing.finish(cleared);
        assert_eq!(
            sampling.sampled_texels(),
            [255, 0, 0, 255].repeat((SIDE * SIDE) as usize),
            "{usage:?}"
        );
    }
}
