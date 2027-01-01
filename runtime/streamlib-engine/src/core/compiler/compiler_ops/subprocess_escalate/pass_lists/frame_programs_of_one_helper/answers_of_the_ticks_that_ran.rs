// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The answer to a tick that ran, made once its run is over or, for a tick
//! answered at its collection, before its pass list is submitted; and what
//! becomes of the node where such a list is then never submitted.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::super::super::handle_lifecycle::EscalateHandleRegistry;
use super::super::frame_program_ops::PassListRun;
use super::super::imported_versions_leased::{
    ImportedVersionReadByOneSlot, ImportedVersionsLeasedByEachSlot,
};
use super::gpu_times_an_answer_carries::carry_the_gpu_times_found_complete;
use super::{TickAwaitingItsGpuTimes, nanoseconds_of};
use crate::core::error::Error;
use crate::iceoryx2::{
    FrameProgramAnsweredExportedFrame, FrameProgramDelta, FrameProgramDeltaImportedSlot,
    FrameProgramTickAnswered, FrameProgramTickOutcome,
};

/// The ticks of one helper answered at their collection that failed after.
#[derive(Default)]
pub(super) struct TicksFailedOnceAnswered {
    failed: AtomicU64,
    the_next_tick_is_refused: AtomicBool,
}

impl TicksFailedOnceAnswered {
    /// Note that the tick `delta` names, of the program `program`, answered
    /// already, failed with `refusal`: its answer can't be taken back, so the
    /// node is told by its next tick, refused once.
    pub(super) fn note(&self, program: &str, delta: &FrameProgramDelta, refusal: &Error) {
        let failed = self.failed.fetch_add(1, Ordering::SeqCst) + 1;
        self.the_next_tick_is_refused.store(true, Ordering::SeqCst);
        tracing::warn!(
            program,
            tick = delta.tick,
            ticks_failed_once_answered = failed,
            "a tick of a frame program answered at its collection failed after: {refusal}"
        );
    }

    /// Whether the tick asking is the one refused for a tick before it.
    pub(super) fn take_the_refusal_of_the_next_tick(&self) -> bool {
        self.the_next_tick_is_refused.swap(false, Ordering::SeqCst)
    }

    /// How many of the helper's ticks failed once answered.
    #[cfg(test)]
    pub(super) fn counted(&self) -> u64 {
        self.failed.load(Ordering::SeqCst)
    }
}

/// What the answer to one tick of a program is made from, besides its run.
pub(super) struct AnswerOfOneTick<'tick> {
    pub(super) registry: &'tick EscalateHandleRegistry,
    pub(super) delta: &'tick FrameProgramDelta,
    pub(super) decode_ns: u64,
    pub(super) latest_epoch: u32,
    pub(super) imported_versions_leased: &'tick mut ImportedVersionsLeasedByEachSlot,
    pub(super) version_each_slot_reads: Vec<Option<ImportedVersionReadByOneSlot>>,
    pub(super) ticks_awaiting_their_gpu_times: &'tick mut VecDeque<TickAwaitingItsGpuTimes>,
    /// The answer given the tick's run; `None` until one is.
    pub(super) answered: Option<FrameProgramTickAnswered>,
}

impl AnswerOfOneTick<'_> {
    /// The answer to the tick, which runs as `run`, naming the version each
    /// imported slot reads: the program leases it from here on. A tick answered
    /// already keeps that answer.
    pub(super) fn of_the_run(&mut self, run: &PassListRun) -> FrameProgramTickAnswered {
        if let Some(answered) = self.answered {
            return answered;
        }
        let answered = answer_of_a_run(self.delta, run, &self.version_each_slot_reads);
        self.imported_versions_leased
            .lease_the_versions_read(std::mem::take(&mut self.version_each_slot_reads));
        let answered = self.with_what_every_answer_carries(answered);
        self.answered = Some(answered);
        answered
    }

    /// Have a later answer of the program carry the GPU times of `run`, or
    /// this tick's own where it is answered after.
    pub(super) fn await_the_gpu_times_of(&mut self, run: &mut PassListRun) {
        self.ticks_awaiting_their_gpu_times
            .push_back(TickAwaitingItsGpuTimes {
                batch_number: run.batch_number,
                tick: self.delta.tick,
                passes_run: std::mem::take(&mut run.passes_run),
            });
    }

    /// `answered` with the time reading the delta took, the GPU times found
    /// complete and the program's latest epoch.
    pub(super) fn with_what_every_answer_carries(
        &mut self,
        mut answered: FrameProgramTickAnswered,
    ) -> FrameProgramTickAnswered {
        answered.decode_ns = self.decode_ns;
        carry_the_gpu_times_found_complete(
            &mut self.registry.pass_lists_of_the_helper(),
            self.ticks_awaiting_their_gpu_times,
            &mut answered,
        );
        answered.current_epoch = self.latest_epoch;
        answered
    }
}

/// The answer to the tick `delta` names, which ran as `run`, each imported
/// slot reading its version of `version_each_slot_reads`.
fn answer_of_a_run(
    delta: &FrameProgramDelta,
    run: &PassListRun,
    version_each_slot_reads: &[Option<ImportedVersionReadByOneSlot>],
) -> FrameProgramTickAnswered {
    let mut answered = FrameProgramTickAnswered::of(
        delta.program_id,
        delta.epoch,
        delta.tick,
        if run.answered_at_its_submit {
            FrameProgramTickOutcome::Submitted
        } else {
            FrameProgramTickOutcome::Completed
        },
    );
    answered.batch_number = run.batch_number;
    answered.cpu_ns_through_the_submit = nanoseconds_of(run.times.cpu_time_until_the_submit);
    answered.gpu_wait_ns = nanoseconds_of(run.times.gpu_wait);
    answered.host_waits_on_gpu_work_in_the_submission_ns =
        nanoseconds_of(run.times.blocked_on_the_gpu);
    answered.binding_resolution_ns = nanoseconds_of(run.binding_resolution);
    let mut exported_count = 0u32;
    for (entry, exported) in answered.exported.iter_mut().zip(&run.exported_frames) {
        *entry = match &exported.gpu_pool_slot_frame {
            Some(frame) => FrameProgramAnsweredExportedFrame::of(exported.resource, frame),
            None => FrameProgramAnsweredExportedFrame {
                export_index: exported.resource,
                ..FrameProgramAnsweredExportedFrame::NONE
            },
        };
        exported_count += 1;
    }
    answered.exported_count = exported_count;
    for (entry, read) in answered
        .imports_read
        .iter_mut()
        .zip(version_each_slot_reads)
    {
        *entry = read.as_ref().map_or(
            FrameProgramDeltaImportedSlot::NONE,
            ImportedVersionReadByOneSlot::version_read,
        );
    }
    for (entry, read) in answered
        .pixel_buffers_read_after_the_answer
        .iter_mut()
        .zip(&run.pixel_buffers_read_after_the_reply)
    {
        *entry = read.resource;
    }
    answered
}
