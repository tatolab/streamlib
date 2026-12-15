// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a helper's draws and refills of its geometry buffers share: the host
//! copy of each index buffer a draw checks its indices against, and the latest
//! submission that read any of the buffers, which a refill lets complete
//! before it writes.

use super::IndexBytesKeptOnTheHost;
use crate::core::rhi::GpuQueueSubmissionsSnapshot;

/// One helper's geometry buffers as its draws and refills share them.
#[derive(Default)]
pub(crate) struct GeometryBuffersReadOrWritten {
    index_bytes_kept_on_the_host: IndexBytesKeptOnTheHost,
    /// Covers every submission that read the buffers and may still run;
    /// `None` once a refill saw them all complete.
    latest_submissions_reading_them: Option<GpuQueueSubmissionsSnapshot>,
    /// Counted up by every refill of any of the buffers and every release of
    /// one, so a draw resolved under one refill generation checks its
    /// geometry again under another.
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

impl GeometryBuffersReadOrWritten {
    /// The host copy of each index buffer a draw checks its indices against.
    pub(crate) fn index_bytes_kept_on_the_host(&mut self) -> &mut IndexBytesKeptOnTheHost {
        &mut self.index_bytes_kept_on_the_host
    }

    /// Note that `submission` reads the buffers.
    pub(crate) fn read_by(&mut self, submission: GpuQueueSubmissionsSnapshot) {
        self.latest_submissions_reading_them = Some(
            self.latest_submissions_reading_them
                .map_or(submission, |earlier| earlier.covering_both(&submission)),
        );
    }

    /// The submissions that read the buffers and may still run.
    pub(crate) fn latest_submissions_reading_them(&self) -> Option<GpuQueueSubmissionsSnapshot> {
        self.latest_submissions_reading_them
    }

    /// Note that every submission that read the buffers so far has completed.
    pub(crate) fn note_every_submission_reading_them_completed(&mut self) {
        self.latest_submissions_reading_them = None;
    }

    /// The refill generation of the buffers: the same until one of them is
    /// refilled or released.
    pub(crate) fn refill_generation(&self) -> GeometryRefillGeneration {
        self.refill_generation
    }

    /// Note that one of the buffers is refilled or released, so what a draw
    /// checked of them before may no longer hold.
    pub(crate) fn note_a_refill_or_a_release(&mut self) {
        self.refill_generation = self.refill_generation.next();
    }
}
