// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper torn down while a batch it handed off at its submit is held back on
//! the GPU: the teardown ends within the longest a batch's submission may run,
//! and what the GPU may still read stays held.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::{
    drawing_into, kernels_drawing_frames, picture_whose_writes_signal,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_lifecycle::release_everything_a_torn_down_helper_held;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// The longest a batch's submission may run, in place of the engine's own, for
/// a test that holds the GPU back past it.
const A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER: Duration = Duration::from_millis(200);

/// How long the test lets a teardown run before taking it for hung.
const A_TEARDOWN_ENDS_WITHIN: Duration = Duration::from_secs(5);

/// Tear `registry`'s helper down while its batch drawing a picture is held
/// back on the GPU, answering whether the teardown ended within
/// [`A_TEARDOWN_ENDS_WITHIN`] while the GPU was still held, how many holds of
/// batches of graphics draws were kept meanwhile, and what
/// `read_while_the_gpu_is_held` read once the teardown ended, the GPU still
/// held.
fn torn_down_while_its_batch_is_held_back(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    read_while_the_gpu_is_held: impl FnOnce() -> bool,
) -> (bool, usize, bool) {
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let (_picture, _) = picture_whose_writes_signal(sandbox, "torn-down-while-drawn");
    let frames = kernels_drawing_frames(sandbox, registry, &[1]);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    host.hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    std::thread::scope(|scope| {
        // Dropped before the scope joins the teardown's thread, a panic included.
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let drawn = draw(
            sandbox,
            registry,
            drawing_into("held", &frames[0], "torn-down-while-drawn"),
        );
        assert!(matches!(drawn, EscalateResponse::Ok(_)), "{drawn:?}");
        host.wait_on_a_batchs_submission_at_most(Some(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER));
        let tearing_down =
            scope.spawn(|| release_everything_a_torn_down_helper_held(sandbox, registry));
        let tearing_down_since = Instant::now();
        while !tearing_down.is_finished() && tearing_down_since.elapsed() < A_TEARDOWN_ENDS_WITHIN {
            std::thread::sleep(Duration::from_millis(5));
        }
        let ended_while_held = tearing_down.is_finished();
        let holds_kept = host.graphics_batch_holds_awaiting_their_submissions();
        let read_while_held = read_while_the_gpu_is_held();
        host.wait_on_a_batchs_submission_at_most(None);
        gpu.let_go();
        tearing_down.join().expect("the teardown's thread");
        gpu.drain();
        (ended_while_held, holds_kept, read_while_held)
    })
}

/// A helper that drew only graphics, torn down while its batch is held back on
/// the GPU, ends its teardown without waiting on the GPU, and what the batch
/// reads stays held until its submission completes.
#[test]
fn a_graphics_only_helper_torn_down_while_its_batch_is_held_ends_and_keeps_what_it_reads() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let (ended_while_held, holds_kept, _) =
        torn_down_while_its_batch_is_held_back(&sandbox, &registry, || true);
    assert!(
        ended_while_held,
        "the teardown of a helper holding no kernel waited on the GPU held back from its batch"
    );
    assert!(
        holds_kept > 0,
        "what the held-back batch reads was let go of while the GPU may still read it"
    );
}

/// A compute kernel filling an image, which a helper registers.
const A_COMPUTE_KERNEL_SLANG: &str = "\
[[vk::binding(0, 0)]] [format(\"rgba8\")] RWTexture2D<float4> filled_image;
[numthreads(8, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    filled_image[invocation.xy] = float4(1.0, 0.0, 0.0, 1.0);
}
";

/// A helper holding a compute kernel it registered, torn down while its batch
/// is held back on the GPU, ends its teardown within the longest a batch's
/// submission may run, and keeps the kernel registered rather than release it
/// under the GPU.
#[test]
fn a_helper_with_a_kernel_torn_down_while_its_batch_is_held_ends_within_the_bound() {
    use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestRegisterComputeKernel;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let registered = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::RegisterComputeKernel(EscalateRequestRegisterComputeKernel {
            samplers: Vec::new(),
            bindings: Vec::new(),
            push_constant_size: 0,
            request_id: "register-the-kernel".to_string(),
            source: A_COMPUTE_KERNEL_SLANG.to_string(),
            stage: "compute".to_string(),
            entry_point: String::new(),
            spv_hex: String::new(),
        }),
    )
    .expect("a register op is answered");
    let EscalateResponse::Ok(registered) = registered else {
        panic!("registering the kernel failed: {registered:?}");
    };
    let kernel_id = registered.handle_id;
    let (ended_while_held, holds_kept, still_registered) =
        torn_down_while_its_batch_is_held_back(&sandbox, &registry, || {
            sandbox
                .host_inner()
                .compute_kernel_by_id(&kernel_id)
                .is_some()
        });
    assert!(
        ended_while_held,
        "the teardown of a helper holding a kernel waited on the GPU held back from its batch \
         past the longest a batch's submission may run"
    );
    assert!(
        still_registered,
        "the helper's kernel was released while the GPU held back may still use it"
    );
    assert!(
        holds_kept > 0,
        "what the held-back batch reads was let go of while the GPU may still read it"
    );
}
