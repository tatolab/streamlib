// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::super::batches_and_rewrites_of_a_buffer::{
    BatchesAndRewritesOfABuffer, hold_rewrites_back_while_submitting,
};
use crate::core::rhi::GpuQueueSubmissionsSnapshot;

/// Note `batch` submitted binding `buffer`, answering the surface id each
/// rewrite of it under way names it by.
fn note_bound_by(
    buffer: &BatchesAndRewritesOfABuffer,
    batch: GpuQueueSubmissionsSnapshot,
) -> Vec<Arc<str>> {
    // Named twice, as two passes of one batch may bind it.
    hold_rewrites_back_while_submitting([buffer, buffer])
        .note_they_were_submitted_as(batch)
        .surface_ids_of(buffer)
        .to_vec()
}

/// Whichever of a batch and a rewrite is noted later sees the other, and
/// a rewrite is under way until its helper's record of it goes.
#[test]
fn of_a_batch_and_a_rewrite_the_later_noted_sees_the_earlier() {
    let batch = GpuQueueSubmissionsSnapshot::default();

    let batch_first = BatchesAndRewritesOfABuffer::default();
    assert!(note_bound_by(&batch_first, batch).is_empty());
    let rewrite: Arc<str> = "tensor".into();
    assert_eq!(batch_first.note_a_rewrite_begun(&rewrite), Some(batch));

    let rewrite_first = BatchesAndRewritesOfABuffer::default();
    assert_eq!(rewrite_first.note_a_rewrite_begun(&rewrite), None);
    assert_eq!(rewrite_first.note_a_rewrite_begun(&rewrite), None);
    assert_eq!(
        note_bound_by(&rewrite_first, batch),
        vec![Arc::clone(&rewrite)]
    );
    drop(rewrite);
    assert!(note_bound_by(&rewrite_first, batch).is_empty());
}

/// A submission the queue refused is noted on nothing, and a rewrite after it
/// waits for no batch.
#[test]
fn a_refused_submission_is_noted_on_no_buffer() {
    let buffer = BatchesAndRewritesOfABuffer::default();
    drop(hold_rewrites_back_while_submitting([&buffer]));
    assert_eq!(buffer.note_a_rewrite_begun(&"tensor".into()), None);
}

/// Two helpers rewriting one buffer under one surface id are two
/// rewrites: one ending leaves the other under way.
#[test]
fn one_helpers_rewrite_ending_leaves_anothers_under_way() {
    let buffer = BatchesAndRewritesOfABuffer::default();
    let one: Arc<str> = "tensor".into();
    let another: Arc<str> = "tensor".into();
    buffer.note_a_rewrite_begun(&one);
    buffer.note_a_rewrite_begun(&another);

    drop(one);
    assert!(buffer.is_being_rewritten());
    drop(another);
    assert!(!buffer.is_being_rewritten());
}

/// A submission reads the batches binding the buffers it holds through what it
/// holds: one batch's snapshot covers them all, and there is none before any.
///
/// Fail-without-fix: read them through the buffer, and the thread waits for a
/// lock it holds itself.
#[test]
fn a_submission_holding_rewrites_back_sees_the_batches_binding_the_buffers() {
    let (bound, unbound) = (
        BatchesAndRewritesOfABuffer::default(),
        BatchesAndRewritesOfABuffer::default(),
    );
    let batch = GpuQueueSubmissionsSnapshot::default();
    note_bound_by(&bound, batch);

    let none_bound = hold_rewrites_back_while_submitting([&unbound]).batches_binding_them();
    assert_eq!(none_bound, None);
    let one_bound = hold_rewrites_back_while_submitting([&unbound, &bound]).batches_binding_them();
    assert_eq!(one_bound, Some(batch));
}
