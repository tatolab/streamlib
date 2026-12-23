// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pixel buffers this helper's lists still copy out of on the GPU, and the
//! wait a CPU write of one sends first.
//!
//! A list copying out of a pixel buffer is answered at its submit, so the GPU
//! reads the pixel buffer after the reply, and the CPU writes it through this
//! helper's own mapping without waiting on the GPU. The reply names each pixel
//! buffer it reads that way under its batch number, and a later reply names
//! the batch among its completed ones once the GPU has run it. A write of a
//! pixel buffer no such batch still reads asks the engine nothing; one a batch
//! may still read sends `wait_for_the_gpu_reads_of_a_pixel_buffer`, answered
//! once the GPU has read it.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::escalate_round_trip_waiting_on_the_gpu_to_parent;

/// The batch noted for the reads of a tick never answered, whose number this
/// helper was not told: past every batch the engine numbers, so no reply names
/// it completed and only a wait ends it.
const THE_BATCH_OF_A_TICK_NEVER_ANSWERED: u64 = u64::MAX;

/// The pixel buffers a helper keeps the batch reading each of, at most: a
/// queue writing no timestamps never says that a program's batch completed.
pub(crate) const PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH: usize = 256;

/// The latest-numbered batch of this helper that copied out of each pixel
/// buffer, until a reply names the batch completed or a wait for it is
/// answered. Past [`PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH`] the pixel buffers of
/// the oldest batches are let go of, and a write of any pixel buffer not kept
/// then waits, as it may be one of them.
#[derive(Default)]
pub(crate) struct PixelBufferReadsOfThisHelpersLists {
    reads: Mutex<ReadsStillRunning>,
}

#[derive(Default)]
struct ReadsStillRunning {
    /// By the pixel buffer's surface id.
    batch_reading_each_pixel_buffer: HashMap<String, u64>,
    /// The latest batch whose pixel buffer was let go of. Kept for good, so a
    /// write waits once too often rather than once too seldom.
    latest_batch_let_go_of: Option<u64>,
}

impl ReadsStillRunning {
    /// Let go of the pixel buffers of the oldest batches past those kept.
    fn let_go_of_the_oldest(&mut self) {
        while self.batch_reading_each_pixel_buffer.len() > PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH {
            let Some(oldest) = self
                .batch_reading_each_pixel_buffer
                .iter()
                .min_by_key(|(_, reading)| **reading)
                .map(|(surface_id, _)| surface_id.clone())
            else {
                return;
            };
            let let_go_of = self.batch_reading_each_pixel_buffer.remove(&oldest);
            self.latest_batch_let_go_of = self.latest_batch_let_go_of.max(let_go_of);
        }
    }
}

impl PixelBufferReadsOfThisHelpersLists {
    /// Note what the reply to a `declare_frame_program` names: each of
    /// `completed_batches` no longer reads the pixel buffers it copied out
    /// of, and the reply's own `batch_number` reads each of
    /// `pixel_buffers_read_after_the_reply`.
    pub(crate) fn note_a_reply(
        &self,
        batch_number: Option<u64>,
        completed_batches: impl IntoIterator<Item = u64>,
        pixel_buffers_read_after_the_reply: Vec<String>,
    ) {
        let completed_batches: Vec<u64> = completed_batches.into_iter().collect();
        let mut reads = self.reads.lock();
        if !completed_batches.is_empty() {
            reads
                .batch_reading_each_pixel_buffer
                .retain(|_, reading| !completed_batches.contains(reading));
        }
        // The latest batch reading a pixel buffer is kept, as batches complete
        // in the order they are numbered: replies to lists sent from two
        // threads may be noted in either order.
        if let Some(batch_number) = batch_number {
            for surface_id in pixel_buffers_read_after_the_reply {
                reads
                    .batch_reading_each_pixel_buffer
                    .entry(surface_id)
                    .and_modify(|reading| *reading = (*reading).max(batch_number))
                    .or_insert(batch_number);
            }
            reads.let_go_of_the_oldest();
        }
    }

    /// Note that a tick the engine never answered named each of `surface_ids`,
    /// so it may copy out of any that is a pixel buffer. The wait a write asks
    /// for covers the copies the engine has submitted by then, and not one of a
    /// tick it has yet to submit.
    pub(crate) fn note_a_tick_never_answered(&self, surface_ids: Vec<String>) {
        self.note_a_reply(Some(THE_BATCH_OF_A_TICK_NEVER_ANSWERED), [], surface_ids);
    }

    /// The batch that last copied out of the pixel buffer `surface_id` and is
    /// not yet named completed, or for one not kept the latest that may have;
    /// `None` where none is.
    pub(crate) fn batch_still_reading(&self, surface_id: &str) -> Option<u64> {
        let reads = self.reads.lock();
        reads
            .batch_reading_each_pixel_buffer
            .get(surface_id)
            .copied()
            .or(reads.latest_batch_let_go_of)
    }

    /// How many pixel buffers are kept with the batch reading each.
    #[cfg(test)]
    pub(crate) fn pixel_buffers_kept(&self) -> usize {
        self.reads.lock().batch_reading_each_pixel_buffer.len()
    }

    /// Note that the engine answered a wait for the reads of the pixel buffer
    /// `surface_id` asked while `batch_number` read it; a batch noted since is
    /// kept.
    fn note_the_reads_waited_for(&self, surface_id: &str, batch_number: u64) {
        let mut reads = self.reads.lock();
        if reads.batch_reading_each_pixel_buffer.get(surface_id) == Some(&batch_number) {
            reads.batch_reading_each_pixel_buffer.remove(surface_id);
        }
    }
}

/// What a pixel buffer this helper acquired reaches to wait, before a CPU
/// write, for the GPU's reads of it this helper's lists left running.
pub(crate) struct HelperPixelBufferWritesWaitForTheGpuReads {
    pub(super) reads_of_this_helpers_lists: Arc<PixelBufferReadsOfThisHelpersLists>,
    pub(super) escalate_request_to_parent: Py<PyAny>,
}

impl HelperPixelBufferWritesWaitForTheGpuReads {
    /// Return once no list of this helper still copies out of the pixel
    /// buffer `surface_id` on the GPU: at once, asking nothing, where every
    /// list that may have is named completed; otherwise once the engine answers
    /// `wait_for_the_gpu_reads_of_a_pixel_buffer`, whose refusal raises.
    pub(crate) fn wait_for_the_reads_of(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> PyResult<()> {
        let Some(batch_number) = self
            .reads_of_this_helpers_lists
            .batch_still_reading(surface_id)
        else {
            return Ok(());
        };
        let op = PyDict::new(python);
        op.set_item("op", "wait_for_the_gpu_reads_of_a_pixel_buffer")?;
        op.set_item("surface_id", surface_id)?;
        escalate_round_trip_waiting_on_the_gpu_to_parent(
            python,
            &self.escalate_request_to_parent,
            &op,
        )?;
        self.reads_of_this_helpers_lists
            .note_the_reads_waited_for(surface_id, batch_number);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
