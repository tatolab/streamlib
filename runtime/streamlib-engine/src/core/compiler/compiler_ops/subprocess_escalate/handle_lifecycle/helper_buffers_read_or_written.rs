// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a helper's batches and its rewrites of the buffers they read share:
//! the host copy of each index buffer a draw checks its indices against, and,
//! for its geometry buffers and for the storage buffers another process may
//! import, the latest submission that read any of them, which a rewrite of one
//! lets complete before it writes.

use super::IndexBytesKeptOnTheHost;
use crate::core::rhi::GpuQueueSubmissionsSnapshot;

/// The kinds of buffer a helper rewrites while its batches may still read
/// them, each tracked apart so a rewrite of one kind waits only for the
/// submissions reading that kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HelperBuffersRead {
    /// The vertex and index buffers a draw pulls from, which the engine
    /// refills.
    Geometry,
    /// The storage buffers another process may import, which a helper
    /// holding one as a tensor writes in place.
    StorageBuffersAnotherProcessMayImport,
}

/// One helper's buffers as its batches and its rewrites share them.
#[derive(Default)]
pub(crate) struct HelperBuffersReadOrWritten {
    index_bytes_kept_on_the_host: IndexBytesKeptOnTheHost,
    /// Covers every submission that read the geometry buffers and may still
    /// run; `None` once a refill saw them all complete.
    latest_submissions_reading_the_geometry: Option<GpuQueueSubmissionsSnapshot>,
    /// Covers every submission that read a storage buffer another process may
    /// import and may still run; `None` once a rewrite saw them all complete.
    latest_submissions_reading_a_storage_buffer_another_process_may_import:
        Option<GpuQueueSubmissionsSnapshot>,
    /// Counted up by every refill of any of the geometry buffers and every
    /// release of one, so a draw resolved under one refill generation checks
    /// its geometry again under another.
    refill_generation: GeometryRefillGeneration,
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

    fn latest_submissions_reading_mut(
        &mut self,
        read: HelperBuffersRead,
    ) -> &mut Option<GpuQueueSubmissionsSnapshot> {
        match read {
            HelperBuffersRead::Geometry => &mut self.latest_submissions_reading_the_geometry,
            HelperBuffersRead::StorageBuffersAnotherProcessMayImport => {
                &mut self.latest_submissions_reading_a_storage_buffer_another_process_may_import
            }
        }
    }

    /// Note that `submission` reads buffers of the kind `read` names.
    pub(crate) fn read_by(
        &mut self,
        read: HelperBuffersRead,
        submission: GpuQueueSubmissionsSnapshot,
    ) {
        let latest = self.latest_submissions_reading_mut(read);
        *latest = Some(latest.map_or(submission, |earlier| earlier.covering_both(&submission)));
    }

    /// The submissions that read buffers of the kind `read` names and may
    /// still run.
    pub(crate) fn latest_submissions_reading(
        &self,
        read: HelperBuffersRead,
    ) -> Option<GpuQueueSubmissionsSnapshot> {
        match read {
            HelperBuffersRead::Geometry => self.latest_submissions_reading_the_geometry,
            HelperBuffersRead::StorageBuffersAnotherProcessMayImport => {
                self.latest_submissions_reading_a_storage_buffer_another_process_may_import
            }
        }
    }

    /// Note that every submission that read buffers of the kind `read` names
    /// so far has completed.
    pub(crate) fn note_every_submission_reading_completed(&mut self, read: HelperBuffersRead) {
        *self.latest_submissions_reading_mut(read) = None;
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
