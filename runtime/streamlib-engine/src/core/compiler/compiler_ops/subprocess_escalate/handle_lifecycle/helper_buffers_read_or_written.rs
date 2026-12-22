// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a helper's batches and its rewrites of the buffers they read share:
//! the host copy of each index buffer a draw checks its indices against; for
//! its geometry buffers, the latest submission that read any of them, which a
//! refill of one lets complete before it writes; for each pixel buffer a batch copied
//! out of, the submissions that did, which a write of it through the helper's
//! own mapping lets complete first; and the buffers the helper writes outside
//! the engine: each tensor it holds a writable view of, which a batch binding
//! one waits for, and each pixel buffer it handed out as a raw handle, which a
//! batch copying out of one waits for.

use std::collections::HashMap;
use std::sync::Weak;

use super::{EscalateHandleRegistry, IndexBytesKeptOnTheHost, RegisteredHandle};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::context::GpuContext;
use crate::core::rhi::{Buffer, GpuQueueSubmissionsSnapshot};
use crate::vulkan::rhi::HostVulkanBuffer;

/// What a helper rewrites while batches may still read it.
#[derive(Clone, Copy)]
pub(crate) enum BufferRewrittenOnceUnread<'tensor> {
    /// One of the helper's vertex or index buffers, which the engine refills
    /// once the helper's own draws reading any of them completed.
    AGeometryBuffer,
    /// A storage buffer another process may import, which a helper holding it
    /// as a tensor writes in place once the batches of every helper binding it
    /// completed.
    ATensorAnotherProcessMayImport(&'tensor Buffer),
}

impl BufferRewrittenOnceUnread<'_> {
    /// What the rewrite waits for, as a refusal of a wait that runs out names
    /// it.
    pub(crate) fn what_its_rewrite_waits_for(self) -> &'static str {
        match self {
            Self::AGeometryBuffer => {
                "a refill of a geometry buffer, for the draws reading the helper's geometry buffers"
            }
            Self::ATensorAnotherProcessMayImport(_) => {
                "a rewrite of a tensor storage buffer, for the batches binding it"
            }
        }
    }
}

/// One helper's buffers as its batches and its rewrites share them.
#[derive(Default)]
pub(crate) struct HelperBuffersReadOrWritten {
    index_bytes_kept_on_the_host: IndexBytesKeptOnTheHost,
    /// What covers every submission that read any of the geometry buffers and
    /// may still run; `None` once a refill saw them all complete.
    submissions_reading_geometry_buffers: Option<GpuQueueSubmissionsSnapshot>,
    /// For each pixel buffer, by its surface id, what covers every
    /// submission that copied out of it and was last seen running.
    submissions_reading_each_pixel_buffer: HashMap<String, GpuQueueSubmissionsSnapshot>,
    /// The buffers the helper writes outside the engine's queue: each tensor
    /// it holds a writable view of, from the rewrite's start until it ends or
    /// the helper lets go of the tensor, and each pixel buffer whose memory it
    /// handed out as a raw handle, until the helper lets go of it.
    written_outside_the_engine: Vec<BufferWrittenOutsideTheEngine>,
    /// Counted up by every refill of any of the geometry buffers and every
    /// release of one, so a draw resolved under one refill generation checks
    /// its geometry again under another.
    refill_generation: GeometryRefillGeneration,
}

/// A buffer a helper writes outside the engine, by the surface id it names
/// the buffer by, and what it is written as.
struct BufferWrittenOutsideTheEngine {
    surface_id: String,
    written_as: WrittenOutsideTheEngineAs,
}

/// What a helper writes a buffer outside the engine as.
enum WrittenOutsideTheEngineAs {
    /// A tensor it holds a writable view of. The record keeps none of the
    /// tensor's memory, so it holds no pool frame against its pool's reuse.
    Tensor(Weak<HostVulkanBuffer>),
    /// A pixel buffer whose memory it handed out as a raw handle.
    PixelBufferHandedOutAsARawHandle,
}

impl BufferWrittenOutsideTheEngine {
    fn is_a_pixel_buffer_handed_out_as_a_raw_handle(&self) -> bool {
        matches!(
            self.written_as,
            WrittenOutsideTheEngineAs::PixelBufferHandedOutAsARawHandle
        )
    }

    fn is_the_tensor(&self, tensor: &Buffer) -> bool {
        matches!(&self.written_as, WrittenOutsideTheEngineAs::Tensor(written) if tensor.is_named_by(written))
    }

    /// Whether the buffer is gone: a tensor whose memory every holder let go
    /// of. A pixel buffer is kept by surface id alone.
    fn is_gone(&self) -> bool {
        matches!(&self.written_as, WrittenOutsideTheEngineAs::Tensor(written) if written.strong_count() == 0)
    }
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

    /// Note that `submission` reads geometry buffers.
    pub(crate) fn geometry_buffers_read_by(&mut self, submission: GpuQueueSubmissionsSnapshot) {
        let latest = &mut self.submissions_reading_geometry_buffers;
        *latest = Some(latest.map_or(submission, |earlier| earlier.covering_both(&submission)));
    }

    /// The submissions a rewrite of `rewritten` waits for, which may still
    /// run.
    pub(crate) fn submissions_reading(
        &self,
        rewritten: BufferRewrittenOnceUnread<'_>,
    ) -> Option<GpuQueueSubmissionsSnapshot> {
        match rewritten {
            BufferRewrittenOnceUnread::AGeometryBuffer => self.submissions_reading_geometry_buffers,
            BufferRewrittenOnceUnread::ATensorAnotherProcessMayImport(tensor) => {
                tensor.host_inner().batches_binding_it()
            }
        }
    }

    /// Note that `seen_complete`, the submissions a rewrite of `rewritten`
    /// waited for, have completed; one noted since is kept.
    pub(crate) fn note_the_submissions_reading_completed(
        &mut self,
        rewritten: BufferRewrittenOnceUnread<'_>,
        seen_complete: &GpuQueueSubmissionsSnapshot,
    ) {
        match rewritten {
            BufferRewrittenOnceUnread::AGeometryBuffer => {
                if self.submissions_reading_geometry_buffers.as_ref() == Some(seen_complete) {
                    self.submissions_reading_geometry_buffers = None;
                }
            }
            BufferRewrittenOnceUnread::ATensorAnotherProcessMayImport(tensor) => tensor
                .host_inner()
                .note_the_batches_binding_it_completed(seen_complete),
        }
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
            self.submissions_reading_each_pixel_buffer
                .entry(surface_id.clone())
                .and_modify(|latest| *latest = latest.covering_both(&submission))
                .or_insert(submission);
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
        self.note_written_outside_the_engine(
            surface_id,
            WrittenOutsideTheEngineAs::Tensor(tensor.weak_reference()),
        );
    }

    /// Note that the helper handed out the memory of the pixel buffer
    /// `surface_id` names as a raw handle, which native code writes outside
    /// the engine's queue with no wait on the GPU.
    pub(crate) fn note_a_pixel_buffer_handed_out_as_a_raw_handle(&mut self, surface_id: &str) {
        self.note_written_outside_the_engine(
            surface_id,
            WrittenOutsideTheEngineAs::PixelBufferHandedOutAsARawHandle,
        );
    }

    /// Note the buffer `surface_id` names written outside the engine as
    /// `written_as`, once per surface id and kind.
    fn note_written_outside_the_engine(
        &mut self,
        surface_id: &str,
        written_as: WrittenOutsideTheEngineAs,
    ) {
        let noted_already = self.written_outside_the_engine.iter().any(|written| {
            written.surface_id == surface_id
                && std::mem::discriminant(&written.written_as)
                    == std::mem::discriminant(&written_as)
        });
        if !noted_already {
            self.written_outside_the_engine
                .push(BufferWrittenOutsideTheEngine {
                    surface_id: surface_id.to_string(),
                    written_as,
                });
        }
    }

    /// Whether the helper handed out the memory of the pixel buffer
    /// `surface_id` names as a raw handle and has not let go of it, so a
    /// batch copying out of it is waited on before its reply.
    pub(crate) fn is_a_pixel_buffer_handed_out_as_a_raw_handle(&self, surface_id: &str) -> bool {
        self.written_outside_the_engine.iter().any(|written| {
            written.surface_id == surface_id
                && written.is_a_pixel_buffer_handed_out_as_a_raw_handle()
        })
    }

    /// Forget the pixel buffer `surface_id` names as handed out as a raw
    /// handle, the helper having released its handle of it.
    pub(crate) fn forget_a_pixel_buffer_handed_out_as_a_raw_handle(&mut self, surface_id: &str) {
        self.written_outside_the_engine.retain(|written| {
            written.surface_id != surface_id
                || !written.is_a_pixel_buffer_handed_out_as_a_raw_handle()
        });
    }

    /// How many buffers the helper is noted writing outside the engine.
    #[cfg(test)]
    pub(crate) fn count_of_buffers_written_outside_the_engine(&self) -> usize {
        self.written_outside_the_engine.len()
    }

    /// Note that the helper's writable view of `tensor` is closed, or the
    /// tensor let go of.
    pub(crate) fn note_a_rewrite_outside_the_engine_ended(&mut self, tensor: &Buffer) {
        self.written_outside_the_engine
            .retain(|written| !written.is_the_tensor(tensor));
    }

    /// Forget each write outside the engine of a buffer the helper let go of,
    /// whether or not a tensor's rewrite was ever ended: a tensor whose memory
    /// is gone, or a surface `host_gpu_context` finds neither a check-out nor
    /// a claim on the frame holds any more. A surface it keeps no record of
    /// is kept.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn forget_the_writes_of_buffers_let_go_of(&mut self, host_gpu_context: &GpuContext) {
        self.written_outside_the_engine.retain(|written| {
            !written.is_gone()
                && host_gpu_context
                    .whether_another_process_holds_the_surface(&written.surface_id)
                    .unwrap_or(true)
        });
    }

    /// Whether the helper holds a writable view of the tensor `buffer` it
    /// writes outside the engine's queue, so a batch binding it is waited on
    /// before its reply.
    pub(crate) fn is_written_outside_the_engine(&self, buffer: &Buffer) -> bool {
        self.written_outside_the_engine
            .iter()
            .any(|written| written.is_the_tensor(buffer))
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

impl EscalateHandleRegistry {
    /// Note, under one hold of the helper's buffers, what letting go of
    /// `released` ends: the rewrite outside the engine of each tensor among
    /// them, the raw-handle export of each pixel buffer among them, and,
    /// where a geometry buffer is among them, the refill generation, with
    /// each index buffer's host copy forgotten. Takes no hold where none of
    /// them is a buffer it tracks.
    pub(super) fn note_the_buffers_let_go_of<'released>(
        &self,
        released: impl IntoIterator<Item = (&'released str, &'released RegisteredHandle)>,
    ) {
        let released: Vec<_> = released
            .into_iter()
            .filter_map(|(handle_id, handle)| {
                let tensor = handle.storage_buffer_another_process_may_import();
                (handle.is_geometry_buffer() || tensor.is_some() || handle.is_pixel_buffer())
                    .then_some((handle_id, handle, tensor))
            })
            .collect();
        if released.is_empty() {
            return;
        }
        let mut helper_buffers = self.hold_the_helper_buffers();
        if released
            .iter()
            .any(|(_, handle, _)| handle.is_geometry_buffer())
        {
            helper_buffers.note_a_refill_or_a_release();
        }
        for (handle_id, handle, tensor) in released {
            if handle.is_index_buffer() {
                helper_buffers
                    .index_bytes_kept_on_the_host()
                    .forget(handle_id);
            }
            if let Some(tensor) = tensor {
                helper_buffers.note_a_rewrite_outside_the_engine_ended(tensor);
            }
            if handle.is_pixel_buffer() {
                helper_buffers.forget_a_pixel_buffer_handed_out_as_a_raw_handle(handle_id);
            }
        }
    }
}
