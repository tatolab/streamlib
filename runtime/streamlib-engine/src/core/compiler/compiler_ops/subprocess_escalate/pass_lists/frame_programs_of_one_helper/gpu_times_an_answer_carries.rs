// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The GPU times of a program's completed ticks, as a later tick's answer
//! carries them.

use std::collections::VecDeque;

use super::super::super::graphics::PassListsOfOneHelper;
use super::{TICKS_AWAITING_THEIR_GPU_TIMES, TickAwaitingItsGpuTimes, nanoseconds_of};
use crate::iceoryx2::{FrameProgramAnsweredGpuTime, FrameProgramTickAnswered};

/// Carry in `answered` the GPU time of each pass of each tick of
/// `ticks_awaiting` whose batch has completed since, by tick and pass, each
/// tick's behind the time of the whole tick, which counts the passes of it
/// the answer has no room for: an answer has room for every whole tick
/// first, and those left out are counted as lost. Then stop waiting for the
/// oldest ticks past the
/// [`TICKS_AWAITING_THEIR_GPU_TIMES`] a program keeps waiting for.
pub(super) fn carry_the_gpu_times_found_complete(
    pass_lists: &mut PassListsOfOneHelper,
    ticks_awaiting: &mut VecDeque<TickAwaitingItsGpuTimes>,
    answered: &mut FrameProgramTickAnswered,
) {
    let mut completed_ticks = Vec::new();
    ticks_awaiting.retain(|awaiting| {
        let Some(completed) =
            pass_lists.take_the_gpu_times_kept_for_its_program(awaiting.batch_number)
        else {
            return true;
        };
        let mut each_pass = Vec::with_capacity(awaiting.passes_run.len());
        let mut not_named = 0;
        for timed in completed.gpu_time_of_each_pass.iter().flatten() {
            // A copy the engine recorded ahead of the program's passes is none
            // of them: its time counts in the whole tick's alone.
            let Some(Some(pass)) = awaiting.passes_run.get(timed.place) else {
                continue;
            };
            // A place an answer cannot name, at or past the whole tick's
            // sentinel, is left out.
            match u16::try_from(*pass).ok().and_then(|pass| {
                FrameProgramAnsweredGpuTime::of_a_pass(
                    awaiting.tick,
                    pass,
                    nanoseconds_of(timed.time),
                )
            }) {
                Some(entry) => each_pass.push(entry),
                None => not_named += 1,
            }
        }
        completed_ticks.push(GpuTimesOfACompletedTick {
            tick: awaiting.tick,
            whole_tick: completed.gpu_execution.map(nanoseconds_of),
            each_pass,
            not_named,
        });
        false
    });
    carry_the_gpu_times_of(&completed_ticks, answered);
    stop_waiting_for_the_ticks_past(ticks_awaiting, TICKS_AWAITING_THEIR_GPU_TIMES, pass_lists);
}

/// The GPU times of one tick whose batch completed, in nanoseconds.
pub(super) struct GpuTimesOfACompletedTick {
    pub(super) tick: u64,
    /// The time of its whole submission; `None` when the queue writes no
    /// timestamps, and then no pass has one either.
    pub(super) whole_tick: Option<u64>,
    /// An entry for each pass timed, in the program's order.
    pub(super) each_pass: Vec<FrameProgramAnsweredGpuTime>,
    /// How many timed passes no entry can name.
    pub(super) not_named: usize,
}

/// Fill `answered` with the times of `completed_ticks`, oldest first: each
/// whole tick's, then as many of its passes as leave room for the whole ticks
/// after it.
pub(super) fn carry_the_gpu_times_of(
    completed_ticks: &[GpuTimesOfACompletedTick],
    answered: &mut FrameProgramTickAnswered,
) {
    let mut whole_ticks_to_come = completed_ticks
        .iter()
        .filter(|completed| completed.whole_tick.is_some())
        .count();
    let mut entries = Vec::with_capacity(answered.gpu_times.len());
    let mut lost = 0;
    for completed in completed_ticks {
        let room = answered
            .gpu_times
            .len()
            .saturating_sub(entries.len() + whole_ticks_to_come);
        let carried = completed.each_pass.len().min(room);
        let left_out = completed.each_pass.len() - carried + completed.not_named;
        lost += left_out;
        if let Some(gpu_ns) = completed.whole_tick {
            whole_ticks_to_come -= 1;
            entries.push(FrameProgramAnsweredGpuTime::of_the_whole_tick(
                completed.tick,
                gpu_ns,
                u32::try_from(left_out).unwrap_or(u32::MAX),
            ));
        }
        entries.extend_from_slice(&completed.each_pass[..carried]);
    }
    // Reached only by more whole ticks than an answer has entries.
    lost += entries.len().saturating_sub(answered.gpu_times.len());
    entries.truncate(answered.gpu_times.len());
    answered.gpu_times[..entries.len()].copy_from_slice(&entries);
    answered.gpu_times_count = entries.len() as u32;
    answered.gpu_times_lost = u32::try_from(lost).unwrap_or(u32::MAX);
}

/// Stop waiting for the GPU times of the oldest of `ticks_awaiting` past
/// the newest `kept`, the helper forgetting the batch of each, so neither
/// the batch nor its times are kept for an answer no tick will give.
pub(super) fn stop_waiting_for_the_ticks_past(
    ticks_awaiting: &mut VecDeque<TickAwaitingItsGpuTimes>,
    kept: usize,
    pass_lists: &mut PassListsOfOneHelper,
) {
    let past = ticks_awaiting.len().saturating_sub(kept);
    pass_lists.forget_the_batches(
        ticks_awaiting
            .drain(..past)
            .map(|awaiting| awaiting.batch_number),
    );
}
