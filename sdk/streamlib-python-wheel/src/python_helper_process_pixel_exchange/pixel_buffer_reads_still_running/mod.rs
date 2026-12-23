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
use streamlib_gpu_frame_import_client::GpuPoolClaimTablesOfThisImporter;

use super::escalate_round_trip_waiting_on_the_gpu_to_parent;

/// The first batch noted for a one-shot list or a tick that may run, or have
/// run, on the GPU though no answer named what it reads, nor the number it ran
/// under: past every batch the engine numbers, so no answer names it or one
/// past it completed, and only a wait ends it. Each such run after it is noted
/// one further, so a wait asked before it ends none of its reads.
const THE_FIRST_BATCH_OF_A_RUN_NO_ANSWER_NAMED_THE_READS_OF: u64 = 1 << 63;

/// The pixel buffers a helper keeps the batches reading each of, at most: a
/// queue writing no timestamps never says that a program's batch completed.
pub(crate) const PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH: usize = 256;

/// The engine's thread that ran a batch of this helper. Each runs its batches
/// one at a time, and submits a batch, or submits nothing for it, before it
/// numbers the next, so the batches it submitted complete in the order they are
/// numbered. One it submitted nothing for is named complete at once, whatever
/// those before it still do. One thread's batch may be numbered before the
/// other's and submitted after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EngineThreadRunningABatch {
    /// The bridge's escalate worker, which runs every one-shot list.
    EscalateWorker,
    /// The bridge's frame program worker, which runs every program's ticks.
    FrameProgramWorker,
}

/// The latest batch each thread of the engine ran among some of this helper's,
/// none where every one of the thread's completed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LatestBatchOfEachThread {
    of_the_escalate_worker: Option<u64>,
    of_the_frame_program_worker: Option<u64>,
}

impl LatestBatchOfEachThread {
    fn of(&mut self, thread: EngineThreadRunningABatch) -> &mut Option<u64> {
        match thread {
            EngineThreadRunningABatch::EscalateWorker => &mut self.of_the_escalate_worker,
            EngineThreadRunningABatch::FrameProgramWorker => &mut self.of_the_frame_program_worker,
        }
    }

    fn is_none(&self) -> bool {
        *self == Self::default()
    }

    /// The later of the two threads' batches, by number.
    fn latest_numbered(&self) -> Option<u64> {
        self.of_the_escalate_worker
            .max(self.of_the_frame_program_worker)
    }

    fn note(&mut self, thread: EngineThreadRunningABatch, batch_number: u64) {
        let latest = self.of(thread);
        *latest = (*latest).max(Some(batch_number));
    }

    fn note_each_of(&mut self, others: Self) {
        self.of_the_escalate_worker = self
            .of_the_escalate_worker
            .max(others.of_the_escalate_worker);
        self.of_the_frame_program_worker = self
            .of_the_frame_program_worker
            .max(others.of_the_frame_program_worker);
    }

    /// Forget the batch of `thread` where `completed`, or one it ran before
    /// `completed`.
    fn forget_through(&mut self, thread: EngineThreadRunningABatch, completed: u64) {
        let latest = self.of(thread);
        *latest = latest.filter(|latest| *latest > completed);
    }

    /// Forget each thread's batch that is still the one `waited_for` holds.
    fn forget_those_waited_for(&mut self, waited_for: Self) {
        if self.of_the_escalate_worker == waited_for.of_the_escalate_worker {
            self.of_the_escalate_worker = None;
        }
        if self.of_the_frame_program_worker == waited_for.of_the_frame_program_worker {
            self.of_the_frame_program_worker = None;
        }
    }
}

/// The latest batch of each of the engine's threads that copied out of each
/// pixel buffer, until an answer names it completed or a wait for it is
/// answered. Past [`PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH`] the pixel buffers of
/// the oldest batches are let go of, and a write of any pixel buffer not kept
/// waits, as it may be one of them, until their batches completed.
#[derive(Default)]
pub(crate) struct PixelBufferReadsOfThisHelpersLists {
    reads: Mutex<ReadsStillRunning>,
}

#[derive(Default)]
struct ReadsStillRunning {
    /// By the pixel buffer's surface id.
    batches_reading_each_pixel_buffer: HashMap<String, LatestBatchOfEachThread>,
    /// The latest batches whose pixel buffers were let go of.
    let_go_of: LatestBatchOfEachThread,
    /// The runs noted so far that no answer named the reads of.
    runs_no_answer_named_the_reads_of: u64,
}

impl ReadsStillRunning {
    /// Forget the batches of `thread` through `completed`.
    fn forget_through(&mut self, thread: EngineThreadRunningABatch, completed: u64) {
        self.batches_reading_each_pixel_buffer.retain(|_, reading| {
            reading.forget_through(thread, completed);
            !reading.is_none()
        });
        self.let_go_of.forget_through(thread, completed);
    }

    /// Let go of the pixel buffers of the oldest batches past those kept.
    fn let_go_of_the_oldest(&mut self) {
        while self.batches_reading_each_pixel_buffer.len() > PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH {
            let Some(oldest) = self
                .batches_reading_each_pixel_buffer
                .iter()
                .min_by_key(|(_, reading)| reading.latest_numbered())
                .map(|(surface_id, _)| surface_id.clone())
            else {
                return;
            };
            if let Some(reading) = self.batches_reading_each_pixel_buffer.remove(&oldest) {
                self.let_go_of.note_each_of(reading);
            }
        }
    }
}

impl PixelBufferReadsOfThisHelpersLists {
    /// Note what the engine's answer to a one-shot list or a tick, which
    /// `thread` ran, names: the batches of `thread` through the latest of
    /// `completed_batches` no longer read the pixel buffers they copied out
    /// of, and the answer's own `batch_number` reads each of
    /// `pixel_buffers_read_after_the_answer`. An answer naming its own batch
    /// completed ends no read: the engine submitted nothing for an empty list,
    /// and names each batch completed before one it waited on by its own
    /// number. Answers may be noted in another order than their batches ran in.
    pub(crate) fn note_an_answer(
        &self,
        thread: EngineThreadRunningABatch,
        batch_number: Option<u64>,
        completed_batches: impl IntoIterator<Item = u64>,
        pixel_buffers_read_after_the_answer: Vec<String>,
    ) {
        let mut reads = self.reads.lock();
        if let Some(latest_completed) = completed_batches
            .into_iter()
            .filter(|completed| Some(*completed) != batch_number)
            .max()
        {
            reads.forget_through(thread, latest_completed);
        }
        if let Some(batch_number) = batch_number {
            for surface_id in pixel_buffers_read_after_the_answer {
                reads
                    .batches_reading_each_pixel_buffer
                    .entry(surface_id)
                    .or_default()
                    .note(thread, batch_number);
            }
            reads.let_go_of_the_oldest();
        }
    }

    /// Note that a one-shot list or a tick of `thread` named each of
    /// `surface_ids`, and that no answer says which it reads: it was never
    /// answered, or refused, which it may be after its submission. It may copy
    /// out of any that is a pixel buffer.
    ///
    /// The wait a write then asks for runs on the escalate worker. It comes
    /// there behind every one-shot list sent before it, so it covers the copies
    /// of one never answered whether or not it had been submitted. Of a tick it
    /// covers the copies submitted by then, and not one the engine has yet to
    /// submit.
    pub(crate) fn note_a_run_no_answer_named_the_reads_of(
        &self,
        thread: EngineThreadRunningABatch,
        surface_ids: Vec<String>,
    ) {
        let runs_before_it = {
            let mut reads = self.reads.lock();
            let runs_before_it = reads.runs_no_answer_named_the_reads_of;
            reads.runs_no_answer_named_the_reads_of += 1;
            runs_before_it
        };
        self.note_an_answer(
            thread,
            Some(THE_FIRST_BATCH_OF_A_RUN_NO_ANSWER_NAMED_THE_READS_OF + runs_before_it),
            [],
            surface_ids,
        );
    }

    /// The latest batches that may still copy out of the pixel buffer
    /// `surface_id`: for one not kept, those let go of. `None` where none may.
    fn batches_that_may_still_read(&self, surface_id: &str) -> Option<LatestBatchOfEachThread> {
        let reads = self.reads.lock();
        reads
            .batches_reading_each_pixel_buffer
            .get(surface_id)
            .copied()
            .or_else(|| (!reads.let_go_of.is_none()).then_some(reads.let_go_of))
    }

    /// How many pixel buffers are kept with the batches reading each.
    #[cfg(test)]
    pub(crate) fn pixel_buffers_kept(&self) -> usize {
        self.reads.lock().batches_reading_each_pixel_buffer.len()
    }

    /// Note that the engine answered a wait for the reads of the pixel buffer
    /// `surface_id` asked while `waited_for` read it; a batch noted since is
    /// kept.
    fn note_the_reads_waited_for(&self, surface_id: &str, waited_for: LatestBatchOfEachThread) {
        let mut reads = self.reads.lock();
        let Some(reading) = reads.batches_reading_each_pixel_buffer.get_mut(surface_id) else {
            return;
        };
        reading.forget_those_waited_for(waited_for);
        if reading.is_none() {
            reads.batches_reading_each_pixel_buffer.remove(surface_id);
        }
    }
}

/// What a pixel buffer this helper acquired reaches to wait, before a CPU
/// write, for the GPU's reads of it this helper's lists left running.
pub(crate) struct HelperPixelBufferWritesWaitForTheGpuReads {
    pub(super) reads_of_this_helpers_lists: Arc<PixelBufferReadsOfThisHelpersLists>,
    pub(super) gpu_pool_claim_tables: Arc<GpuPoolClaimTablesOfThisImporter>,
    pub(super) escalate_request_to_parent: Py<PyAny>,
}

impl HelperPixelBufferWritesWaitForTheGpuReads {
    /// Return once no list of this helper still copies out of the pixel
    /// buffer `surface_id` on the GPU: at once, asking nothing, where every
    /// list that may have is named completed; otherwise once the engine answers
    /// `wait_for_the_gpu_reads_of_a_pixel_buffer`, whose refusal raises. The
    /// pixel buffer holds what no message brought from here on.
    pub(crate) fn wait_for_the_reads_of(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> PyResult<()> {
        self.gpu_pool_claim_tables
            .note_a_brought_frame_is_written_here(surface_id);
        let Some(may_still_read) = self
            .reads_of_this_helpers_lists
            .batches_that_may_still_read(surface_id)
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
            .note_the_reads_waited_for(surface_id, may_still_read);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
