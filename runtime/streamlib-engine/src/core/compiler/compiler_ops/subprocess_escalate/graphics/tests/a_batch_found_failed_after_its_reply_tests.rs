// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch answered at its submit whose completion is found failed later, as
//! on a lost device, fails its node: at the helper's next batch, or at the
//! helper's teardown when no batch comes after it. On the lost GPU the node is
//! failed for that loss, whichever read of its work finds it.

use super::a_frame_past_the_budget_tests::GpuHeldBackFromTheNextBatch;
use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::batches_held_back_under_test::{drawing_into, kernels_drawing_frames};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_lifecycle::release_everything_a_torn_down_helper_held;
use crate::core::context::NextBatchCompletionReadUnderTest;
use crate::vulkan::rhi::device::device_loss::loss_faked_under_test::with_the_gpu_lost_on_this_thread;

/// A batch drawn and answered at its submit, then the next read of a batch's
/// completion failed: the helper's next batch is refused naming the failed
/// one, and the node is failed with the same words.
#[test]
fn a_batch_found_failed_at_the_helpers_next_batch_fails_the_node() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "found-failed-later");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1, 2]);
    let first = draw(
        &sandbox,
        &registry,
        drawing_into("first", &frames[0], "found-failed-later"),
    );
    let EscalateResponse::Ok(first) = first else {
        panic!("the first batch failed: {first:?}");
    };
    assert_eq!(first.batch_number, Some(0));

    sandbox
        .host_inner()
        .have_the_next_batch_completion_read_find(NextBatchCompletionReadUnderTest::Fails);
    let next = draw(
        &sandbox,
        &registry,
        drawing_into("next", &frames[1], "found-failed-later"),
    );
    let refusal = refusal_message(next);
    assert!(
        refusal.contains("batch 0") && refusal.contains("did not complete"),
        "the next batch is refused naming the failed one: {refusal}"
    );
    let failure = registry
        .failure_the_node_reported_of_itself()
        .expect("the node is failed");
    assert!(
        failure.contains("batch 0") && failure.contains("did not complete"),
        "the node is failed naming the batch that did not complete: {failure}"
    );
}

/// A batch drawn and answered at its submit, then its completion read failed
/// as its helper is torn down: no later batch comes to find it, so the
/// teardown fails the node.
#[test]
fn a_batch_found_failed_at_the_helpers_teardown_fails_the_node() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "found-failed-at-teardown");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    let last = draw(
        &sandbox,
        &registry,
        drawing_into("last", &frames[0], "found-failed-at-teardown"),
    );
    assert!(matches!(last, EscalateResponse::Ok(_)), "{last:?}");

    sandbox
        .host_inner()
        .have_the_next_batch_completion_read_find(NextBatchCompletionReadUnderTest::Fails);
    release_everything_a_torn_down_helper_held(&sandbox, &registry);
    let failure = registry
        .failure_the_node_reported_of_itself()
        .expect("the teardown fails the node");
    assert!(
        failure.contains("batch 0") && failure.contains("did not complete"),
        "the node is failed naming the batch that did not complete: {failure}"
    );
}

fn assert_the_node_is_failed_for_the_lost_gpu(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
) {
    let failure = registry
        .failure_the_node_reported_of_itself()
        .expect("the node is failed");
    assert!(
        failure.contains(&sandbox.host_inner().device().inner.name())
            && failure.contains("is lost (VK_ERROR_DEVICE_LOST)"),
        "the node is failed naming the lost GPU: {failure}"
    );
}

/// A frame drawn, then the GPU lost before the project's step coordinator
/// reads the frames of its nodes. The GPU is held back until then: the draw
/// itself lets go of a frame it finds complete, which leaves none to read.
///
/// Fail-without-fix: fail the node in the words of the read that failed, and
/// the project shows a frame that did not complete, not the GPU it lost.
#[test]
fn a_node_whose_frame_is_read_on_the_lost_gpu_is_failed_for_the_loss() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "read-on-the-lost-gpu");
    let registry = EscalateHandleRegistry::new();
    let kernels = kernels_drawing_frames(&sandbox, &registry, &[1]);
    let mut frame =
        batch_of_one_under_test(drawing_into("frame", &kernels[0], "read-on-the-lost-gpu"));
    frame.frame_number = Some(0);
    let held_back = GpuHeldBackFromTheNextBatch::holding(&sandbox);
    let held_gpu = held_back.let_go_on_drop();
    let drawn = answered(&sandbox, &registry, frame_program_of(frame));
    assert!(matches!(drawn, EscalateResponse::Ok(_)), "{drawn:?}");

    let gpu = sandbox.host_inner();
    with_the_gpu_lost_on_this_thread(|| {
        gpu.graphics_frames_in_flight_budget()
            .fail_each_node_with_a_frame_taken_for_hung(gpu);
    });
    held_gpu.let_go();
    held_gpu.drain();

    assert_the_node_is_failed_for_the_lost_gpu(&sandbox, &registry);
}

/// A batch drawn, then the GPU lost before the helper's next one, which reads
/// whether the first completed.
///
/// Fail-without-fix: as above, for the read the helper's own next batch makes.
#[test]
fn a_node_whose_next_batch_finds_the_gpu_lost_is_failed_for_the_loss() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "lost-before-the-next-batch");
    let registry = EscalateHandleRegistry::new();
    let kernels = kernels_drawing_frames(&sandbox, &registry, &[1, 2]);
    let [first, next] = [&kernels[0], &kernels[1]]
        .map(|kernel| drawing_into("batch", kernel, "lost-before-the-next-batch"));
    let drawn = draw(&sandbox, &registry, first);
    assert!(matches!(drawn, EscalateResponse::Ok(_)), "{drawn:?}");

    let refused = with_the_gpu_lost_on_this_thread(|| draw(&sandbox, &registry, next));

    assert!(matches!(refused, EscalateResponse::Err(_)), "{refused:?}");
    assert_the_node_is_failed_for_the_lost_gpu(&sandbox, &registry);
}
