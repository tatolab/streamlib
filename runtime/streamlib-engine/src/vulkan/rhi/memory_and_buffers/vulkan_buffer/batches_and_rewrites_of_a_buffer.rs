// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The batches binding a buffer another process may import, whichever helper
//! submitted them, and the rewrites of it helpers make outside the engine's
//! queue. A rewrite and a batch are each noted in one step that also reads
//! the other, so of any two the later noted sees the earlier: a rewrite waits
//! for the batches noted before it, and a batch noted during a rewrite is
//! waited on before its reply. Nothing is held between a batch's submit and
//! its noting, which a batch submitted with the rest of its compile could not
//! hold without waiting on itself.

use std::sync::{Arc, Weak};

use parking_lot::Mutex;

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
    fn rewrites_under_way(&mut self) -> Vec<Arc<str>> {
        self.rewritten_as
            .retain(|surface_id| surface_id.strong_count() > 0);
        self.rewritten_as.iter().filter_map(Weak::upgrade).collect()
    }
}

impl BatchesAndRewritesOfABuffer {
    /// Note that `submission` is a batch binding the buffer, and answer the
    /// surface id each rewrite under way names it by.
    pub(crate) fn note_bound_by(&self, submission: GpuQueueSubmissionsSnapshot) -> Vec<Arc<str>> {
        let mut noted = self.noted.lock();
        noted.batches_binding_it = Some(
            noted
                .batches_binding_it
                .map_or(submission, |earlier| earlier.covering_both(&submission)),
        );
        noted.rewrites_under_way()
    }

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
