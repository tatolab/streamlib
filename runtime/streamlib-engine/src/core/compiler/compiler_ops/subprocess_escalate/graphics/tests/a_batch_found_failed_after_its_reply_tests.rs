// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch answered at its submit whose completion is found failed later, as
//! on a lost device, fails its node: at the helper's next batch, or at the
//! helper's teardown when no batch comes after it.

use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::batches_held_back_under_test::{drawing_into, kernels_drawing_frames};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_lifecycle::release_everything_a_torn_down_helper_held;
use crate::core::context::NextBatchCompletionReadUnderTest;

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
