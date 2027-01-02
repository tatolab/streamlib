// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a helper's batches and its rewrites of the buffers they read share:
//! the host copy of each index buffer a draw checks its indices against; for
//! its geometry buffers, the latest submission that read any of them, which a
//! refill of one lets complete before it writes where it is not submitted
//! behind them, and the refills that were; for each pixel buffer a batch
//! copied out of, the submissions that did, which a write of it through the
//! helper's own mapping lets complete first; and the buffers the helper writes
//! outside the engine: each tensor it holds a writable view of, whose rewrite
//! is under way for every helper's batches binding it while the record of it is
//! kept, and each pixel buffer it handed out as a raw handle, which a batch
//! copying out of one waits for.

use std::collections::HashMap;
use std::sync::{Arc, MutexGuard, Weak};

use super::{EscalateHandleRegistry, IndexBytesKeptOnTheHost, RegisteredHandle};
use crate::core::context::GpuContext;
use crate::core::rhi::{Buffer, GpuQueueSubmissionsSnapshot, MeshesNamedInAVertexBuffer};
use crate::vulkan::rhi::{HostVulkanBuffer, locked_recording_the_wait};

/// The most bytes one helper's refills of its geometry buffers hold staged at
/// once: one past them waits for the draws ahead of it, so a scene uploaded a
/// staging at a time is not staged whole.
pub(crate) const MOST_BYTES_OF_REFILLS_IN_FLIGHT: u64 = 16 * 1024 * 1024;

/// The most refills of its geometry buffers one helper has submitted and not
/// seen complete, each holding a staging and a command buffer whatever its
/// bytes: one past them waits as one past the bytes does.
pub(crate) const MOST_REFILLS_IN_FLIGHT: usize = 256;

/// One helper's buffers as its batches and its rewrites share them.
#[derive(Default)]
pub(crate) struct HelperBuffersReadOrWritten {
    index_bytes_kept_on_the_host: IndexBytesKeptOnTheHost,
    /// The meshes the helper named in each vertex buffer, by its surface id.
    meshes_named_in_vertex_buffers: HashMap<String, Arc<MeshesNamedInAVertexBuffer>>,
    /// What covers every submission that read any of the geometry buffers and
    /// may still run; `None` once a refill saw them all complete.
    submissions_reading_geometry_buffers: Option<GpuQueueSubmissionsSnapshot>,
    /// Each refill of a geometry buffer submitted and not seen complete, and
    /// how many bytes it copies.
    refills_in_flight: Vec<(GpuQueueSubmissionsSnapshot, u64)>,
    /// For each pixel buffer, by its surface id, what covers every
    /// submission that copied out of it and was last seen running.
    submissions_reading_each_pixel_buffer: HashMap<String, GpuQueueSubmissionsSnapshot>,
    /// The buffers the helper writes outside the engine's queue: each tensor
    /// it holds a writable view of, from the rewrite's start until it ends or
    /// the helper lets go of the tensor, and each pixel buffer whose memory it
    /// handed out as a raw handle, until the helper lets go of it.
    written_outside_the_engine: Vec<BufferWrittenOutsideTheEngine>,
    raw_handles_handed_out: u64,
    /// Counted up by every refill of any of the geometry buffers and every
    /// release of one, so a draw resolved under one refill generation checks
    /// its geometry again under another.
    refill_generation: GeometryRefillGeneration,
}

/// A buffer a helper writes outside the engine, by the surface id it names
/// the buffer by, and what it is written as.
struct BufferWrittenOutsideTheEngine {
    surface_id: Arc<str>,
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

    /// Name the meshes of the vertex buffer `surface_id`, in place of those it
    /// had: a draw checked before tells its meshes anew.
    pub(crate) fn name_the_meshes_of_the_vertex_buffer(
        &mut self,
        surface_id: &str,
        named: MeshesNamedInAVertexBuffer,
    ) {
        if named.is_empty() {
            self.meshes_named_in_vertex_buffers.remove(surface_id);
        } else {
            self.meshes_named_in_vertex_buffers
                .insert(surface_id.to_owned(), Arc::new(named));
        }
        self.note_a_refill_or_a_release();
    }

    /// The meshes the helper named in the vertex buffer `surface_id`.
    pub(crate) fn meshes_named_in_the_vertex_buffer(
        &self,
        surface_id: &str,
    ) -> Option<Arc<MeshesNamedInAVertexBuffer>> {
        self.meshes_named_in_vertex_buffers.get(surface_id).cloned()
    }

    /// Note that `submission` reads geometry buffers.
    pub(crate) fn geometry_buffers_read_by(&mut self, submission: GpuQueueSubmissionsSnapshot) {
        let latest = &mut self.submissions_reading_geometry_buffers;
        *latest = Some(latest.map_or(submission, |earlier| earlier.covering_both(&submission)));
    }

    /// The submissions a refill of a geometry buffer waits for, which may still
    /// run.
    pub(crate) fn submissions_reading_geometry_buffers(
        &self,
    ) -> Option<GpuQueueSubmissionsSnapshot> {
        self.submissions_reading_geometry_buffers
    }

    /// Note that `seen_complete`, the submissions reading geometry buffers,
    /// have completed; one noted since is kept.
    pub(crate) fn note_the_reads_of_geometry_buffers_completed(
        &mut self,
        seen_complete: &GpuQueueSubmissionsSnapshot,
    ) {
        if self.submissions_reading_geometry_buffers.as_ref() == Some(seen_complete) {
            self.submissions_reading_geometry_buffers = None;
        }
    }

    /// Whether a refill of `byte_count` bytes may be submitted behind the
    /// draws and refills still running rather than wait for them, forgetting
    /// each refill `has_completed` finds complete.
    pub(crate) fn a_refill_fits_beside_those_in_flight(
        &mut self,
        byte_count: u64,
        has_completed: impl Fn(&GpuQueueSubmissionsSnapshot) -> bool,
    ) -> bool {
        self.refills_in_flight
            .retain(|(submission, _)| !has_completed(submission));
        if self.refills_in_flight.len() >= MOST_REFILLS_IN_FLIGHT {
            return false;
        }
        let in_flight: u64 = self.refills_in_flight.iter().map(|(_, bytes)| bytes).sum();
        in_flight.saturating_add(byte_count) <= MOST_BYTES_OF_REFILLS_IN_FLIGHT
    }

    /// Note that `submission` copies `byte_count` bytes into a geometry buffer
    /// and is not waited for.
    pub(crate) fn note_a_refill_in_flight(
        &mut self,
        submission: GpuQueueSubmissionsSnapshot,
        byte_count: u64,
    ) {
        self.refills_in_flight.push((submission, byte_count));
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

    /// Whether the helper is noted holding a writable view of `tensor`.
    pub(crate) fn a_rewrite_outside_the_engine_is_under_way(&self, tensor: &Buffer) -> bool {
        self.written_outside_the_engine
            .iter()
            .any(|written| written.is_the_tensor(tensor))
    }

    /// Note that the helper holds a writable view of `tensor`, named by
    /// `surface_id`, that it writes outside the engine's queue, and answer the
    /// batches of any helper binding the tensor that may still run.
    pub(crate) fn note_a_rewrite_outside_the_engine_begun(
        &mut self,
        surface_id: &str,
        tensor: &Buffer,
    ) -> Option<GpuQueueSubmissionsSnapshot> {
        let noted_as = self.note_written_outside_the_engine(
            surface_id,
            WrittenOutsideTheEngineAs::Tensor(tensor.weak_reference()),
        );
        tensor
            .host_inner()
            .batches_and_rewrites()
            .note_a_rewrite_begun(noted_as)
    }

    /// Note that the helper handed out the memory of the pixel buffer
    /// `surface_id` names as a raw handle, which native code writes outside
    /// the engine's queue with no wait on the GPU.
    pub(crate) fn note_a_pixel_buffer_handed_out_as_a_raw_handle(&mut self, surface_id: &str) {
        self.raw_handles_handed_out += 1;
        self.note_written_outside_the_engine(
            surface_id,
            WrittenOutsideTheEngineAs::PixelBufferHandedOutAsARawHandle,
        );
    }

    /// Note the buffer `surface_id` names written outside the engine as
    /// `written_as`, once per surface id and kind, and answer the surface id
    /// its record keeps.
    fn note_written_outside_the_engine(
        &mut self,
        surface_id: &str,
        written_as: WrittenOutsideTheEngineAs,
    ) -> &Arc<str> {
        let noted = &mut self.written_outside_the_engine;
        let place = noted
            .iter()
            .position(|written| {
                *written.surface_id == *surface_id
                    && std::mem::discriminant(&written.written_as)
                        == std::mem::discriminant(&written_as)
            })
            .unwrap_or_else(|| {
                noted.push(BufferWrittenOutsideTheEngine {
                    surface_id: surface_id.into(),
                    written_as,
                });
                noted.len() - 1
            });
        &noted[place].surface_id
    }

    /// Whether the helper handed out the memory of the pixel buffer
    /// `surface_id` names as a raw handle and has not let go of it, so a
    /// batch copying out of it is waited on before its reply.
    pub(crate) fn is_a_pixel_buffer_handed_out_as_a_raw_handle(&self, surface_id: &str) -> bool {
        self.written_outside_the_engine.iter().any(|written| {
            *written.surface_id == *surface_id
                && written.is_a_pixel_buffer_handed_out_as_a_raw_handle()
        })
    }

    /// How many times the helper handed out a pixel buffer's memory as a raw
    /// handle, those it has let go of since included.
    pub(crate) fn raw_handles_handed_out(&self) -> u64 {
        self.raw_handles_handed_out
    }

    /// Forget the pixel buffer `surface_id` names as handed out as a raw
    /// handle, the helper having released its handle of it.
    pub(crate) fn forget_a_pixel_buffer_handed_out_as_a_raw_handle(&mut self, surface_id: &str) {
        self.written_outside_the_engine.retain(|written| {
            *written.surface_id != *surface_id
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
    pub(crate) fn forget_the_writes_of_buffers_let_go_of(&mut self, host_gpu_context: &GpuContext) {
        self.written_outside_the_engine.retain(|written| {
            !written.is_gone()
                && host_gpu_context
                    .whether_another_process_holds_the_surface(&written.surface_id)
                    .unwrap_or(true)
        });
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

/// What a recording calls the lock of a helper's buffers.
const LOCK_OF_THE_HELPERS_BUFFERS: &str = "the node's buffers";

impl EscalateHandleRegistry {
    /// Hold this helper's buffers against every other draw and rewrite of
    /// theirs until the guard drops, with the host copies of their index
    /// buffers. A tick holding them until the rest of its compile is submitted
    /// is submitted without the members its compile waits for. Recovers from
    /// poisoning: a copy is written whole by one refill's copy, which cannot
    /// panic part way.
    pub(crate) fn hold_the_helper_buffers(&self) -> MutexGuard<'_, HelperBuffersReadOrWritten> {
        self.frame_programs_of_the_helper().lock_what_a_tick_holds(
            LOCK_OF_THE_HELPERS_BUFFERS,
            &self.helper_buffers_read_or_written,
        )
    }

    /// [`Self::hold_the_helper_buffers`] for a tick submitted with the rest of
    /// its compile, which has nothing submitted: what holds them waits for no
    /// compile.
    pub(crate) fn hold_the_helper_buffers_in_a_tick_of_a_compile(
        &self,
    ) -> MutexGuard<'_, HelperBuffersReadOrWritten> {
        locked_recording_the_wait(
            LOCK_OF_THE_HELPERS_BUFFERS,
            &self.helper_buffers_read_or_written,
        )
    }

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
            if handle.is_geometry_buffer() {
                helper_buffers
                    .meshes_named_in_vertex_buffers
                    .remove(handle_id);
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
