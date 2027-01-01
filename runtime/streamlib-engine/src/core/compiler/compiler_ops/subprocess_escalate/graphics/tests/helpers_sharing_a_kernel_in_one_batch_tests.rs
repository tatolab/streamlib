// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Two helpers drawing one cached kernel, recorded into one batch: each draws
//! through the kernel its own registration holds, over the shared pipeline
//! with a descriptor ring of its own, so the batch runs as many of each
//! helper's draws as that helper's ring holds.

use std::sync::Arc;

use super::concurrent_helper_draw_batch_tests::{
    SIDE, red_of_every_pixel, shade_of, the_shaded_kernel,
};
use super::*;
use crate::core::context::TextureAccessLeft;
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, DeclaredKernel, KernelInterface, LoadOp, PassDeclaration, PassKind,
    RasterDraw, RasterPass, ResourceAccess, UniformBufferFill,
};
use crate::core::context::{BoundKernel, BoundResource, PassListBoundForOneSubmission};
use crate::core::rhi::DrawCall;

/// Two helpers register the one shaded kernel, then one batch draws it twice
/// for each, every slot of each helper's ring: it is submitted without a
/// refusal and without waiting for a free slot, and each target holds the
/// shade staged on its own draw's slot. Both helpers' kernels are bound under
/// the one kernel id.
///
/// Red with a list binding one kernel per kernel id: the second helper's
/// draws run through the first helper's ring, four passes against two slots,
/// and the batch is refused.
#[test]
fn two_helpers_drawing_one_kernel_through_every_slot_of_their_rings_share_one_batch() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("two helpers' draws of one kernel in one batch: no GPU — skipping");
        return;
    };
    let helpers = [EscalateHandleRegistry::new(), EscalateHandleRegistry::new()];
    let kernel_ids = helpers
        .each_ref()
        .map(|helper| the_shaded_kernel(&sandbox, helper));
    assert_eq!(
        kernel_ids[0], kernel_ids[1],
        "one shader is one cached kernel"
    );
    let kernel_id = &kernel_ids[0];
    let draws: [(usize, &str, u8); 4] = [
        (0, "one-batch-first-helper-a", 20),
        (0, "one-batch-first-helper-b", 90),
        (1, "one-batch-second-helper-a", 160),
        (1, "one-batch-second-helper-b", 230),
    ];
    let waits_for_a_slot_before = sandbox.host_inner().batches_waiting_for_a_free_slot();

    let targets = sandbox
        .escalate(|full| {
            let host = full.host_inner();
            let mut bound = PassListBoundForOneSubmission::default();
            let helpers_kernels = helpers.each_ref().map(|helper| {
                helper
                    .graphics_kernel_the_helper_draws(host, kernel_id)
                    .expect("a helper draws the kernel it registered")
            });
            let bound_kernel_ids = helpers_kernels.each_ref().map(|kernel| {
                bound.bind_the_kernel(kernel_id, BoundKernel::Graphics(Arc::clone(kernel)))
            });
            let mut targets = Vec::with_capacity(draws.len());
            for (helper, surface_id, red) in draws {
                let target = full.acquire_texture(
                    &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                        .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
                )?;
                full.register_texture_left_as(
                    surface_id,
                    target.texture().clone(),
                    TextureAccessLeft::never_written(),
                );
                let registration =
                    full.resolve_texture_registration_by_surface_id(surface_id, None, 0, 0)?;
                let picture =
                    bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration));
                bound.push(PassDeclaration {
                    name: surface_id.to_owned(),
                    kind: PassKind::Raster(RasterPass {
                        draws: None,
                        kernel: DeclaredKernel {
                            kernel_id: bound_kernel_ids[helper].clone(),
                            interface: Arc::new(KernelInterface::of_graphics_kernel_bindings(
                                &helpers_kernels[helper].bindings(),
                            )),
                        },
                        draw: RasterDraw::Draw(DrawCall {
                            vertex_count: 3,
                            instance_count: 1,
                            first_vertex: 0,
                            first_instance: 0,
                            viewport: None,
                            scissor: None,
                        }),
                        index_ranges: None,
                        meshes: None,
                        extent: (SIDE, SIDE),
                        push_constants: Vec::new(),
                        uniform_buffers: vec![UniformBufferFill {
                            binding: 0,
                            bytes: shade_of(red),
                        }],
                    }),
                    accesses: vec![ResourceAccess::target(
                        picture,
                        AccessUsage::ColorTarget { location: 0 },
                        LoadOp::Clear(ClearValue::Color([0.0; 4])),
                    )],
                })?;
                targets.push(target);
            }
            let passes = host.lower_the_pass_list(&bound)?;
            let in_flight = host.submit_the_lowered_passes(&passes, None)?;
            host.wait_for_the_pass_list(in_flight)?;
            Ok(targets)
        })
        .expect("one batch of both helpers' draws of the kernel runs");

    assert_eq!(
        sandbox.host_inner().batches_waiting_for_a_free_slot(),
        waits_for_a_slot_before,
        "the batch waited for a free slot of a ring another helper's draw of it took"
    );
    for ((_, surface_id, red), target) in draws.iter().zip(&targets) {
        assert!(
            red_of_every_pixel(&sandbox, target)
                .iter()
                .all(|drawn| drawn == red),
            "{surface_id} does not hold the shade staged on its own draw's slot"
        );
        sandbox.host_inner().unregister_texture(surface_id);
    }
}
