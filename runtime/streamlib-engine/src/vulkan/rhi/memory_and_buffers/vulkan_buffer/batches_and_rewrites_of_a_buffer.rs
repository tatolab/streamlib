// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The batches binding a buffer another process may import, whichever helper
//! submitted them, and the rewrites of it helpers make outside the engine's
//! queue. A rewrite and a batch are each noted in one step that also reads
//! the other, so of any two the later noted sees the earlier: a rewrite waits
//! for the batches noted before it, and a batch noted during a rewrite is
//! waited on before its reply. A batch's step is its submission to the queue:
//! every rewrite is held back from just before it until the batch is noted.
//! Nothing in that step may wait on a rewrite, or on another batch that does:
//! a rewrite held back could never end.

use std::sync::{Arc, Weak};

use parking_lot::{Mutex, MutexGuard};

use crate::core::rhi::GpuQueueSubmissionsSnapshot;

/// The batches binding one buffer, and the rewrites of it under way outside
/// the engine.
#[derive(Default)]
pub(crate) struct BatchesAndRewritesOfABuffer {
    noted: Mutex<BatchesAndRewritesNoted>,
}

#[derive(Default)]
struct BatchesAndRewritesNoted {
    /// What covers every batch that bound the buffer and may still run;
    /// `None` once a rewrite saw them all complete.
    batches_binding_it: Option<GpuQueueSubmissionsSnapshot>,
    /// Each rewrite under way, by the surface id its helper names the buffer
    /// by, which the helper's own record keeps until the rewrite ends.
    rewritten_as: Vec<Weak<str>>,
}

impl BatchesAndRewritesNoted {
    fn note_bound_by(&mut self, submission: GpuQueueSubmissionsSnapshot) {
        self.batches_binding_it = Some(
            self.batches_binding_it
                .map_or(submission, |earlier| earlier.covering_both(&submission)),
        );
    }

    fn rewrites_under_way(&mut self) -> Vec<Arc<str>> {
        self.rewritten_as
            .retain(|surface_id| surface_id.strong_count() > 0);
        self.rewritten_as.iter().filter_map(Weak::upgrade).collect()
    }
}

impl BatchesAndRewritesOfABuffer {
    /// Note a rewrite of the buffer under way until the last reference to
    /// `surface_id` drops, and answer the batches binding the buffer that may
    /// still run. One already noted under this very reference is noted once.
    pub(crate) fn note_a_rewrite_begun(
        &self,
        surface_id: &Arc<str>,
    ) -> Option<GpuQueueSubmissionsSnapshot> {
        let mut noted = self.noted.lock();
        if !noted
            .rewrites_under_way()
            .iter()
            .any(|under_way| Arc::ptr_eq(under_way, surface_id))
        {
            noted.rewritten_as.push(Arc::downgrade(surface_id));
        }
        noted.batches_binding_it
    }

    /// Note that `seen_complete`, the batches binding the buffer, have
    /// completed; one noted since is kept.
    pub(crate) fn note_the_batches_completed(&self, seen_complete: &GpuQueueSubmissionsSnapshot) {
        let mut noted = self.noted.lock();
        if noted.batches_binding_it.as_ref() == Some(seen_complete) {
            noted.batches_binding_it = None;
        }
    }

    /// Whether any helper's rewrite of the buffer is under way.
    #[cfg(test)]
    pub(crate) fn is_being_rewritten(&self) -> bool {
        !self.noted.lock().rewrites_under_way().is_empty()
    }
}

/// Each buffer a submission binds, held from before its submit until it is
/// noted on them, so no rewrite begins unseen by it and none misses it.
#[must_use = "a submission that went through is noted through note_they_were_submitted_as"]
pub(crate) struct RewritesHeldBackWhileSubmitting<'submission> {
    held: Vec<(
        &'submission BatchesAndRewritesOfABuffer,
        MutexGuard<'submission, BatchesAndRewritesNoted>,
    )>,
}

impl<'submission> RewritesHeldBackWhileSubmitting<'submission> {
    /// What covers every batch binding any of the buffers held that may still
    /// run, for the submission about to bind them to wait for.
    pub(crate) fn batches_binding_them(&self) -> Option<GpuQueueSubmissionsSnapshot> {
        self.held
            .iter()
            .filter_map(|(_, noted)| noted.batches_binding_it)
            .reduce(|one, another| one.covering_both(&another))
    }

    /// Note `submission` on each buffer held, let the rewrites held back go
    /// on, and answer those already under way. Let go of without this, after
    /// a refused submit, nothing is noted.
    pub(crate) fn note_they_were_submitted_as(
        self,
        submission: GpuQueueSubmissionsSnapshot,
    ) -> RewritesUnderWayAtASubmission<'submission> {
        RewritesUnderWayAtASubmission {
            of_each_buffer: self
                .held
                .into_iter()
                .map(|(buffer, mut noted)| {
                    noted.note_bound_by(submission);
                    (buffer, noted.rewrites_under_way())
                })
                .collect(),
        }
    }
}

/// The rewrites under way of each buffer a submission binds, as it was noted.
pub(crate) struct RewritesUnderWayAtASubmission<'submission> {
    of_each_buffer: Vec<(&'submission BatchesAndRewritesOfABuffer, Vec<Arc<str>>)>,
}

impl RewritesUnderWayAtASubmission<'_> {
    /// The surface id each rewrite of `buffer` names it by.
    pub(crate) fn surface_ids_of(&self, buffer: &BatchesAndRewritesOfABuffer) -> &[Arc<str>] {
        self.of_each_buffer
            .iter()
            .find(|(noted, _)| std::ptr::eq(*noted, buffer))
            .map_or(&[], |(_, surface_ids)| surface_ids)
    }
}

/// Hold back every rewrite of each of `buffers` from being noted until the
/// submission binding them is noted or refused. A buffer named more than once
/// is held once, and all are held in one order, so two submissions holding
/// the same buffers never wait on each other.
pub(crate) fn hold_rewrites_back_while_submitting<'submission>(
    buffers: impl IntoIterator<Item = &'submission BatchesAndRewritesOfABuffer>,
) -> RewritesHeldBackWhileSubmitting<'submission> {
    let mut buffers: Vec<&BatchesAndRewritesOfABuffer> = buffers.into_iter().collect();
    buffers.sort_unstable_by_key(|buffer| std::ptr::from_ref(*buffer));
    buffers.dedup_by(|one, another| std::ptr::eq(*one, *another));
    RewritesHeldBackWhileSubmitting {
        held: buffers
            .into_iter()
            .map(|buffer| (buffer, buffer.noted.lock()))
            .collect(),
    }
}
