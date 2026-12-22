// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper torn down while a batch it handed off at its submit is held back on
//! the GPU: the teardown ends without waiting on it, and what the GPU may still
//! read stays held.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::batches_held_back_under_test::{drawing_into, kernels_drawing_frames};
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
/// back on the GPU, its submission taken for hung after
/// `the_longest_a_submission_runs_at_the_teardown`, or the engine's own bound
/// where `None`, answering whether the teardown ended within
/// [`A_TEARDOWN_ENDS_WITHIN`] while the GPU was still held, how many holds of
/// batches of graphics draws were kept meanwhile, and what
/// `read_while_the_gpu_is_held` read once the teardown ended, the GPU still
/// held.
fn torn_down_while_its_batch_is_held_back(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    the_longest_a_submission_runs_at_the_teardown: Option<Duration>,
    read_while_the_gpu_is_held: impl FnOnce() -> bool,
) -> (bool, usize, bool) {
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let (_picture, _) = picture_whose_writes_signal(sandbox, "torn-down-while-drawn");
    let frames = kernels_drawing_frames(sandbox, registry, &[1]);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    std::thread::scope(|scope| {
        // Dropped before the scope joins the teardown's thread, a panic included.
        let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
        let drawn = draw(
            sandbox,
            registry,
            drawing_into("held", &frames[0], "torn-down-while-drawn"),
        );
        assert!(matches!(drawn, EscalateResponse::Ok(_)), "{drawn:?}");
        host.wait_on_a_batchs_submission_at_most(the_longest_a_submission_runs_at_the_teardown);
        let tearing_down =
            scope.spawn(|| release_everything_a_torn_down_helper_held(sandbox, registry));
        let tearing_down_since = Instant::now();
        while !tearing_down.is_finished() && tearing_down_since.elapsed() < A_TEARDOWN_ENDS_WITHIN {
            std::thread::sleep(Duration::from_millis(5));
        }
        let ended_while_held = tearing_down.is_finished();
        let holds_kept = host.pass_list_holds_awaiting_their_submissions();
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
    let (ended_while_held, holds_kept, _) = torn_down_while_its_batch_is_held_back(
        &sandbox,
        &registry,
        Some(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER),
        || true,
    );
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
/// of draws is held back on the GPU, ends its teardown without waiting on that
/// batch, and releases the kernel, which no GPU work uses.
#[test]
fn a_helper_with_a_kernel_torn_down_while_its_batch_is_held_ends_and_releases_the_kernel() {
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
    let (ended_while_held, holds_kept, released) = torn_down_while_its_batch_is_held_back(
        &sandbox,
        &registry,
        Some(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER),
        || {
            sandbox
                .host_inner()
                .compute_kernel_by_id(&kernel_id)
                .is_none()
        },
    );
    assert!(
        ended_while_held,
        "the teardown of a helper holding a kernel waited on the GPU held back from its batch"
    );
    assert!(
        released,
        "the helper's kernel, which no GPU work uses, stayed registered past its teardown"
    );
    assert!(
        holds_kept > 0,
        "what the held-back batch reads was let go of while the GPU may still read it"
    );
}

/// A helper torn down while its batch is held back on the GPU past the longest
/// a batch's submission may run fails its node at the next sweep of the holds,
/// as a read of that batch at the helper's next request would have.
#[test]
fn a_batch_still_running_at_its_helpers_teardown_and_taken_for_hung_later_fails_its_node() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let mut failed_before_the_bound = None;
    let mut still_read_after_the_teardown = 0;
    let (ended_while_held, _, failed_once_taken_for_hung) =
        // The teardown runs under the engine's own bound, so however late it
        // runs its batch is still running; the short bound starts only once
        // the batch is seen handed over.
        torn_down_while_its_batch_is_held_back(&sandbox, &registry, None, || {
            let host = sandbox.host_inner();
            failed_before_the_bound = Some(registry.failure_the_node_reported_of_itself());
            still_read_after_the_teardown = host.pass_lists_whose_readers_went_away_still_read();
            host.wait_on_a_batchs_submission_at_most(Some(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER));
            std::thread::sleep(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER + Duration::from_millis(100));
            host.let_go_of_pass_list_holds_whose_submission_completed();
            registry.failure_the_node_reported_of_itself().is_some()
        });
    assert!(
        ended_while_held,
        "the teardown waited on the GPU held back from its batch"
    );
    assert_eq!(
        failed_before_the_bound,
        Some(None),
        "the node failed before its batch ran past the longest a submission may run"
    );
    assert!(
        failed_once_taken_for_hung,
        "a batch taken for hung after its helper's teardown never failed its node"
    );
    assert_eq!(
        still_read_after_the_teardown, 1,
        "the batch still running at the teardown was not kept to be read"
    );
    assert_eq!(
        sandbox
            .host_inner()
            .pass_lists_whose_readers_went_away_still_read(),
        0,
        "a batch told to its node as failed was still read"
    );
}

/// A batch still running at its helper's teardown that then completes is let
/// go of at the next sweep of the holds without failing its node.
#[test]
fn a_batch_still_running_at_its_helpers_teardown_that_completes_is_let_go_without_failing_its_node()
{
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let (ended_while_held, _, kept_to_be_read) =
        torn_down_while_its_batch_is_held_back(&sandbox, &registry, None, || {
            sandbox
                .host_inner()
                .pass_lists_whose_readers_went_away_still_read()
                == 1
        });
    let host = sandbox.host_inner();
    host.let_go_of_pass_list_holds_whose_submission_completed();
    assert!(
        ended_while_held,
        "the teardown waited on the GPU held back from its batch"
    );
    assert!(
        kept_to_be_read,
        "the batch still running at the teardown was not kept to be read"
    );
    assert_eq!(
        host.pass_lists_whose_readers_went_away_still_read(),
        0,
        "a batch completed after its helper's teardown was still read"
    );
    assert_eq!(
        registry.failure_the_node_reported_of_itself(),
        None,
        "a batch that completed after its helper's teardown failed its node"
    );
}

/// A helper torn down while its batch drawing a kernel it registered is held
/// back on the GPU lets go of the kernel it drew through, over a descriptor
/// ring of its own, without waiting on the GPU: the kernel is kept while the
/// batch may still read its ring, and goes once the batch has run.
#[test]
fn a_torn_down_helpers_own_ring_is_kept_while_its_batch_runs_then_let_go() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = kernels_drawing_frames(&sandbox, &registry, &[1]).remove(0);
    let own_kernel = {
        let own_kernel = registry
            .graphics_kernel_the_helper_draws(sandbox.host_inner(), &kernel_id)
            .expect("a helper draws the kernel it registered");
        let cached_kernel = sandbox
            .host_inner()
            .graphics_kernel_by_id(&kernel_id)
            .expect("a registered kernel is cached");
        assert!(
            !Arc::ptr_eq(&own_kernel, &cached_kernel),
            "the helper draws through the kernel the cache shares, not one of its own"
        );
        Arc::downgrade(&own_kernel)
    };
    let (ended_while_held, _, alive_while_held) = torn_down_while_its_batch_is_held_back(
        &sandbox,
        &registry,
        Some(A_SUBMISSION_IS_TAKEN_FOR_HUNG_AFTER),
        || own_kernel.upgrade().is_some(),
    );
    sandbox
        .host_inner()
        .let_go_of_pass_list_holds_whose_submission_completed();
    assert!(
        ended_while_held,
        "the teardown of a helper drawing through a ring of its own waited on the GPU held back \
         from its batch"
    );
    assert!(
        alive_while_held,
        "the helper's own kernel was freed while its held-back batch may still read its ring"
    );
    assert!(
        own_kernel.upgrade().is_none(),
        "the torn-down helper's own kernel outlived the batch that used it"
    );
}
