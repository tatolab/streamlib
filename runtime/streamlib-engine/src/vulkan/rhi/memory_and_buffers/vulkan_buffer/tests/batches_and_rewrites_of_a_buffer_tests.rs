// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::super::batches_and_rewrites_of_a_buffer::BatchesAndRewritesOfABuffer;
use crate::core::rhi::GpuQueueSubmissionsSnapshot;

/// Whichever of a batch and a rewrite is noted later sees the other, and
/// a rewrite is under way until its helper's record of it goes.
#[test]
fn of_a_batch_and_a_rewrite_the_later_noted_sees_the_earlier() {
    let batch = GpuQueueSubmissionsSnapshot::default();

    let batch_first = BatchesAndRewritesOfABuffer::default();
    assert!(batch_first.note_bound_by(batch).is_empty());
    let rewrite: Arc<str> = "tensor".into();
    assert_eq!(batch_first.note_a_rewrite_begun(&rewrite), Some(batch));

    let rewrite_first = BatchesAndRewritesOfABuffer::default();
    assert_eq!(rewrite_first.note_a_rewrite_begun(&rewrite), None);
    assert_eq!(rewrite_first.note_a_rewrite_begun(&rewrite), None);
    assert_eq!(
        rewrite_first.note_bound_by(batch),
        vec![Arc::clone(&rewrite)]
    );
    drop(rewrite);
    assert!(rewrite_first.note_bound_by(batch).is_empty());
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
