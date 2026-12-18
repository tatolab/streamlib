// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a helper's batches and its rewrites of the buffers they read share:
//! the host copy of each index buffer a draw checks its indices against; for
//! its geometry buffers and for the storage buffers another process may
//! import, the latest submission that read any of them, which a rewrite of
//! one lets complete before it writes; for each pixel buffer a batch copied
//! out of, the submissions that did, which a write of it through the helper's
//! own mapping lets complete first; and the tensors the helper holds a
//! writable view of outside the engine, which a batch binding one waits for.

use std::collections::HashMap;
use std::sync::Weak;

use super::IndexBytesKeptOnTheHost;
use crate::core::rhi::{Buffer, GpuQueueSubmissionsSnapshot};
use crate::vulkan::rhi::HostVulkanBuffer;

/// A kind of buffer a helper rewrites while its batches may still read it,
/// each tracked apart so a rewrite of one kind waits only for the
/// submissions reading that kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HelperBufferKind {
    /// A vertex or index buffer a draw pulls from, which the engine refills.
    Geometry,
    /// A storage buffer another process may import, which a helper holding
    /// one as a tensor writes in place.
    StorageBufferAnotherProcessMayImport,
}

impl HelperBufferKind {
    const COUNT: usize = 2;

    fn index(self) -> usize {
        match self {
            Self::Geometry => 0,
            Self::StorageBufferAnotherProcessMayImport => 1,
        }
    }

    /// What a rewrite of a buffer of this kind waits for, as a refusal of a
    /// wait that runs out names it.
    pub(crate) fn what_a_rewrite_waits_for(self) -> &'static str {
        match self {
            Self::Geometry => {
                "a refill of a geometry buffer, for the draws reading the helper's geometry buffers"
            }
            Self::StorageBufferAnotherProcessMayImport => {
                "a rewrite of a tensor storage buffer, for the batches reading the helper's \
                 storage buffers another process may import"
            }
        }
    }
}

/// One helper's buffers as its batches and its rewrites share them.
#[derive(Default)]
pub(crate) struct HelperBuffersReadOrWritten {
    index_bytes_kept_on_the_host: IndexBytesKeptOnTheHost,
    /// For each kind, by its index, what covers every submission that read
    /// buffers of that kind and may still run; `None` once a rewrite saw
    /// them all complete.
    latest_submissions_reading: [Option<GpuQueueSubmissionsSnapshot>; HelperBufferKind::COUNT],
    /// For each pixel buffer, by its surface id, what covers every
    /// submission that copied out of it and was last seen running.
    submissions_reading_each_pixel_buffer: HashMap<String, GpuQueueSubmissionsSnapshot>,
    /// The tensors the helper holds a writable view of that it writes in
    /// place, outside the engine's queue, from the rewrite's start until it
    /// ends or the helper lets go of the tensor.
    written_outside_the_engine: Vec<TensorWrittenOutsideTheEngine>,
    /// Counted up by every refill of any of the geometry buffers and every
    /// release of one, so a draw resolved under one refill generation checks
    /// its geometry again under another.
    refill_generation: GeometryRefillGeneration,
}

/// A tensor a helper writes outside the engine: the surface id it ordered the
/// rewrite under, and the tensor, which the record keeps none of the memory
/// of, so it holds no pool frame against its pool's reuse.
struct TensorWrittenOutsideTheEngine {
    surface_id: String,
    tensor: Weak<HostVulkanBuffer>,
}

/// A refill generation of a helper's geometry buffers: the same from one
/// refill or release of any of them to the next.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct GeometryRefillGeneration(u64);

impl GeometryRefillGeneration {
    /// The generation after this one.
    pub(crate) fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl HelperBuffersReadOrWritten {
    /// The host copy of each index buffer a draw checks its indices against.
    pub(crate) fn index_bytes_kept_on_the_host(&mut self) -> &mut IndexBytesKeptOnTheHost {
        &mut self.index_bytes_kept_on_the_host
    }

    /// Note that `submission` reads buffers of `kind`.
    pub(crate) fn read_by(
        &mut self,
        kind: HelperBufferKind,
        submission: GpuQueueSubmissionsSnapshot,
    ) {
        let latest = &mut self.latest_submissions_reading[kind.index()];
        *latest = Some(latest.map_or(submission, |earlier| earlier.covering_both(&submission)));
    }

    /// The submissions that read buffers of `kind` and may still run.
    pub(crate) fn latest_submissions_reading(
        &self,
        kind: HelperBufferKind,
    ) -> Option<GpuQueueSubmissionsSnapshot> {
        self.latest_submissions_reading[kind.index()]
    }

    /// Note that every submission that read buffers of `kind` so far has
    /// completed.
    pub(crate) fn note_every_submission_reading_completed(&mut self, kind: HelperBufferKind) {
        self.latest_submissions_reading[kind.index()] = None;
    }

    /// Note that `submission` copies out of each pixel buffer
    /// `pixel_buffers` names, first forgetting every pixel buffer whose
    /// readers `has_completed` finds complete, so only the pixel buffers whose
    /// reads may still run are kept.
    pub(crate) fn pixel_buffers_read_by(
        &mut self,
        pixel_buffers: &[String],
        submission: GpuQueueSubmissionsSnapshot,
        has_completed: impl Fn(&GpuQueueSubmissionsSnapshot) -> bool,
    ) {
        self.submissions_reading_each_pixel_buffer
            .retain(|_, reading| !has_completed(reading));
        for surface_id in pixel_buffers {
            let latest = self
                .submissions_reading_each_pixel_buffer
                .entry(surface_id.clone())
                .or_insert(submission);
            *latest = latest.covering_both(&submission);
        }
    }

    /// The submissions that copied out of the pixel buffer `surface_id` and
    /// may still run.
    pub(crate) fn submissions_reading_the_pixel_buffer(
        &self,
        surface_id: &str,
    ) -> Option<GpuQueueSubmissionsSnapshot> {
        self.submissions_reading_each_pixel_buffer
            .get(surface_id)
            .copied()
    }

    /// Note that `seen_complete`, the submissions reading the pixel buffer
    /// `surface_id`, have completed; one noted since is kept.
    pub(crate) fn note_the_reads_of_the_pixel_buffer_completed(
        &mut self,
        surface_id: &str,
        seen_complete: &GpuQueueSubmissionsSnapshot,
    ) {
        if self.submissions_reading_each_pixel_buffer.get(surface_id) == Some(seen_complete) {
            self.submissions_reading_each_pixel_buffer
                .remove(surface_id);
        }
    }

    /// Note that the helper holds a writable view of `tensor`, named by
    /// `surface_id`, that it writes outside the engine's queue.
    pub(crate) fn note_a_rewrite_outside_the_engine_begun(
        &mut self,
        surface_id: &str,
        tensor: &Buffer,
    ) {
        if !self.is_written_outside_the_engine(tensor) {
            self.written_outside_the_engine
                .push(TensorWrittenOutsideTheEngine {
                    surface_id: surface_id.to_string(),
                    tensor: tensor.weak_reference(),
                });
        }
    }

    /// Note that the helper's writable view of `tensor` is closed, or the
    /// tensor let go of.
    pub(crate) fn note_a_rewrite_outside_the_engine_ended(&mut self, tensor: &Buffer) {
        self.written_outside_the_engine
            .retain(|written| !tensor.is_named_by(&written.tensor));
    }

    /// Forget each rewrite whose tensor is gone, or whose surface
    /// `still_held` says neither a check-out nor a claim on the frame holds
    /// any more: the helper let go of it, whether or not its rewrite was ever
    /// ended.
    pub(crate) fn forget_the_rewrites_of_tensors_let_go_of(
        &mut self,
        still_held: impl Fn(&str) -> bool,
    ) {
        self.written_outside_the_engine
            .retain(|written| written.tensor.strong_count() > 0 && still_held(&written.surface_id));
    }

    /// Whether the helper holds a writable view of `buffer` it writes outside
    /// the engine's queue, so a batch binding it is waited on before its
    /// reply.
    pub(crate) fn is_written_outside_the_engine(&self, buffer: &Buffer) -> bool {
        self.written_outside_the_engine
            .iter()
            .any(|written| buffer.is_named_by(&written.tensor))
    }

    /// The refill generation of the geometry buffers: the same until one of
    /// them is refilled or released.
    pub(crate) fn refill_generation(&self) -> GeometryRefillGeneration {
        self.refill_generation
    }

    /// Note that one of the geometry buffers is refilled or released, so what
    /// a draw checked of them before may no longer hold.
    pub(crate) fn note_a_refill_or_a_release(&mut self) {
        self.refill_generation = self.refill_generation.next();
    }
}
