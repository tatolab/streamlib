// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Two helpers dispatching one cached compute kernel, recorded into one batch:
//! each dispatches through the kernel its own registration holds, over the
//! shared pipeline with batch descriptor sets of its own, so the batch runs as
//! many of each helper's dispatches as that helper's sets hold.

use std::sync::Arc;

use super::concurrent_project_dispatch_tests::{
    WRITE_A_PUSHED_SHADE_SLANG, assert_each_holds_its_own_shade,
};
use super::*;
use crate::core::context::pass_declaration::{
    AccessUsage, ComputePass, DeclaredKernel, KernelInterface, PassDeclaration, PassKind,
    PassStages, ResourceAccess, StorageAccess, SubresourceRange,
};
use crate::core::context::{BoundKernel, BoundResource, PassListBoundForOneSubmission};

/// The shaded kernel, registered by `helper`.
fn the_shaded_kernel_registered_by(
    sandbox: &GpuContextLimitedAccess,
    helper: &EscalateHandleRegistry,
) -> String {
    match handle_register_compute_kernel(
        sandbox,
        helper,
        "reg-shaded".to_string(),
        EscalateRequestRegisterComputeKernel {
            push_constant_size: 4,
            ..register_from_slang(WRITE_A_PUSHED_SHADE_SLANG, "compute")
        },
    ) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("registering the shaded kernel failed: {other:?}"),
    }
}

/// Two helpers register the one shaded kernel, then one batch dispatches it
/// twice for each, every batch descriptor set of each helper's kernel: it is
/// submitted without a refusal and without waiting for a free set, and each
/// texture holds the shade its own dispatch pushed. Both helpers' kernels are
/// bound under the one kernel id.
///
/// Red with a list binding one kernel per kernel id: the second helper's
/// dispatches run through the first helper's sets, four passes against two,
/// and the batch is refused.
#[test]
fn two_helpers_dispatching_one_kernel_through_every_set_of_their_own_share_one_batch() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("two helpers' dispatches of one kernel in one batch: no GPU — skipping");
        return;
    };
    assert_eq!(crate::vulkan::rhi::COMPUTE_BATCH_DESCRIPTOR_SETS, 2);
    let helpers = [EscalateHandleRegistry::new(), EscalateHandleRegistry::new()];
    let kernel_ids = helpers
        .each_ref()
        .map(|helper| the_shaded_kernel_registered_by(&sandbox, helper));
    assert_eq!(
        kernel_ids[0], kernel_ids[1],
        "one shader is one cached kernel"
    );
    let kernel_id = &kernel_ids[0];
    let dispatches: [(usize, &str, u8); 4] = [
        (0, "one-batch-first-helper-a", 30),
        (0, "one-batch-first-helper-b", 90),
        (1, "one-batch-second-helper-a", 150),
        (1, "one-batch-second-helper-b", 210),
    ];
    let held = seeded_chain_textures(&sandbox, dispatches.map(|(_, texture_id, _)| texture_id));
    let waits_for_a_set_before = sandbox.host_inner().batches_waiting_for_a_free_slot();

    sandbox
        .escalate(|full| {
            let host = full.host_inner();
            let mut bound = PassListBoundForOneSubmission::default();
            let helpers_kernels = helpers.each_ref().map(|helper| {
                helper
                    .compute_kernel_the_helper_dispatches(host, kernel_id)
                    .expect("a helper dispatches the kernel it registered")
            });
            let bound_kernel_ids = helpers_kernels.each_ref().map(|kernel| {
                bound.bind_the_kernel(kernel_id, BoundKernel::Compute(Arc::clone(kernel)))
            });
            for (helper, texture_id, shade) in dispatches {
                let registration =
                    full.resolve_texture_registration_by_surface_id(texture_id, None, 0, 0)?;
                let written =
                    bound.resource_of_the_surface(texture_id, BoundResource::Texture(registration));
                bound.push(PassDeclaration {
                    name: texture_id.to_owned(),
                    kind: PassKind::Compute(ComputePass {
                        kernel: DeclaredKernel {
                            kernel_id: bound_kernel_ids[helper].clone(),
                            interface: Arc::new(KernelInterface::of_compute_kernel_bindings(
                                helpers_kernels[helper].host_inner().bindings(),
                            )),
                        },
                        group_count: [1, 1, 1],
                        push_constants: u32::from(shade).to_le_bytes().to_vec(),
                        uniform_buffers: Vec::new(),
                        acceleration_structures: Vec::new(),
                    }),
                    accesses: vec![
                        ResourceAccess::of(
                            written,
                            AccessUsage::StorageImage {
                                binding: 0,
                                access: StorageAccess::Write,
                            },
                            PassStages::COMPUTE_SHADER,
                        )
                        .of_subresources(SubresourceRange::level_of_layer(0, 0)),
                    ],
                })?;
            }
            let passes = host.lower_the_pass_list(&bound)?;
            let in_flight = host.submit_the_lowered_passes(&passes, None)?;
            host.wait_for_the_pass_list(in_flight)?;
            Ok(())
        })
        .expect("one batch of both helpers' dispatches of the kernel runs");

    assert_eq!(
        sandbox.host_inner().batches_waiting_for_a_free_slot(),
        waits_for_a_set_before,
        "the batch waited for a free set of a kernel another helper's dispatch of it took"
    );
    assert_each_holds_its_own_shade(
        &sandbox,
        &dispatches.map(|(_, texture_id, shade)| (texture_id, shade)),
        &held,
    );
    drop(held);
}
