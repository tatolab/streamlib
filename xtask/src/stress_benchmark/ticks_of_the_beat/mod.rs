// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each tick of the beat cost a project one node of which reads the frames of a slower one,
//! such as a compositor over a 15 Hz mask: the queue submissions made for the tick, whether it was
//! held, and how often each of the slower node's frames was claimed.
//!
//! The engine logs each submission made on its own device with the nodes whose work it carries,
//! each on its tick of the beat, and the submissions that carry a tick's work are the ones judged.
//! Those a node off the beat asked for, as the slower node does, are only reported, by the node,
//! beside the newest tick submitted before them. One that names nobody can't be told to be off the
//! beat, so it is judged with that tick's. What a helper submits on a device of its own is in no
//! record read here.

mod claims;
mod ticks_in_the_trace;

use std::collections::BTreeMap;

use anyhow::Result;
use serde::Serialize;

use super::measurement::Spread;
use super::records::MeasuredWindow;
use super::records::frame_program_ticks::{
    FrameProgramTickAnsweredRecord, FrameProgramTickWaitRecord, LogRecordsDroppedRecord,
    QueueSubmissionRecord,
};
use claims::{claims_on_each_version, queue_submissions_of_each_tick, ticks_held};
use ticks_in_the_trace::{
    claims_on_the_slower_frames, each_tick, submissions_in_no_line, the_slower_imports,
    ticks_measured,
};

/// The most queue submissions one tick of the beat may take.
pub const MOST_QUEUE_SUBMISSIONS_OF_A_TICK: u64 = 2;

/// The engine's records a run is read from, each kind over the whole run, in the log's order.
#[derive(Default)]
pub struct FrameProgramTickRecords {
    pub answered: Vec<FrameProgramTickAnsweredRecord>,
    pub submissions: Vec<QueueSubmissionRecord>,
    pub waits: Vec<FrameProgramTickWaitRecord>,
    pub dropped: Vec<LogRecordsDroppedRecord>,
}

/// An import whose frames come from a node slower than the beat.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct SlowerImport {
    /// The node reading the slower node's frames, by its run id.
    pub reader: String,
    pub program_id: u64,
    /// The import's place among the program's imports.
    pub import: u64,
}

/// One tick of the beat, as the window's table lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TickOfTheBeat {
    pub beat_tick: i64,
    /// The submissions that carry work of a run on the tick.
    pub queue_submissions_on_the_beat: u64,
    /// Those made after them, before the next tick's, that name nobody.
    pub queue_submissions_naming_nobody: u64,
    /// Those made there for a node off the beat, by the node; not judged.
    pub queue_submissions_off_the_beat: BTreeMap<String, u64>,
    /// The longest any node's frame program tick took to be answered.
    pub answered_after_ms: f64,
    /// The longest a frame program tick blocked an engine thread on the GPU.
    pub blocked_on_the_gpu_ms: f64,
    /// Each node's frame program tick that did not run, with its outcome.
    pub not_run: Vec<String>,
    /// The slower node's frames read while the GPU still wrote them.
    pub versions_still_written: Vec<String>,
}

impl TickOfTheBeat {
    /// The submissions judged against [`MOST_QUEUE_SUBMISSIONS_OF_A_TICK`].
    pub fn queue_submissions(&self) -> u64 {
        self.queue_submissions_on_the_beat + self.queue_submissions_naming_nobody
    }

    /// Whether the tick did not run, waited on the GPU, there or on an engine thread, or was
    /// answered later than the beat's interval, whatever the cause.
    fn was_held(&self, beat_interval_ms: f64) -> bool {
        !self.not_run.is_empty()
            || !self.versions_still_written.is_empty()
            || self.blocked_on_the_gpu_ms > 0.0
            || self.answered_after_ms > beat_interval_ms
    }
}

/// Whether each tick of the beat took at most [`MOST_QUEUE_SUBMISSIONS_OF_A_TICK`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QueueSubmissionsOfEachTick {
    pub holds: bool,
    pub worst_tick: TickOfTheBeat,
    /// How many ticks took each number of submissions.
    pub ticks_by_queue_submissions: BTreeMap<u64, usize>,
    pub ticks_past_the_most: Vec<i64>,
    /// The submissions the device counted over the window that no line of the project's log is
    /// of, so no tick can be named for them.
    pub in_no_line: u64,
}

/// Whether any tick of the beat was held.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TicksHeld {
    pub holds: bool,
    /// The slowest answered of the ticks held, or of them all when none was.
    pub worst_tick: TickOfTheBeat,
    pub answered_after: Spread,
    pub ticks_held: Vec<i64>,
}

/// Whether each of the slower node's frames was claimed once, however many ticks, programs and
/// imports read it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClaimsOnEachVersion {
    pub holds: bool,
    pub versions: usize,
    pub claims: usize,
    /// The version claimed most often, and how often.
    pub worst_version: String,
    pub claims_on_the_worst_version: usize,
    /// The tick of the beat the worst version was last claimed on.
    pub worst_tick: i64,
    pub versions_claimed_again: Vec<String>,
}

/// What each tick of the beat cost over the measured window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TicksOfTheBeatReading {
    pub first_tick: i64,
    pub last_tick: i64,
    pub slower_imports: Vec<SlowerImport>,
    pub queue_submissions: QueueSubmissionsOfEachTick,
    pub held: TicksHeld,
    pub claims_on_each_version: ClaimsOnEachVersion,
    #[serde(skip)]
    pub ticks: Vec<TickOfTheBeat>,
}

impl TicksOfTheBeatReading {
    /// The reading of `records` over `window`, on a beat of one tick each `beat_interval_ms`;
    /// refused by name for what the records lack.
    pub fn of(
        records: &FrameProgramTickRecords,
        window: &MeasuredWindow,
        beat_interval_ms: f64,
    ) -> Result<Self> {
        let dropped: u64 = records.dropped.iter().map(|record| record.dropped).sum();
        anyhow::ensure!(
            dropped == 0,
            "the runtime dropped {dropped} of the project's log records, so its ticks cannot be read"
        );
        let measured = ticks_measured(&records.answered, window, beat_interval_ms)?;
        let slower_imports = the_slower_imports(&records.answered, window)?;
        let claims = claims_on_the_slower_frames(&records.answered, &slower_imports)?;
        let ticks = each_tick(records, &slower_imports, &measured)?;
        Ok(Self {
            first_tick: *measured.start(),
            last_tick: *measured.end(),
            queue_submissions: queue_submissions_of_each_tick(
                &ticks,
                submissions_in_no_line(records, window),
            )?,
            held: ticks_held(&ticks, beat_interval_ms)?,
            claims_on_each_version: claims_on_each_version(claims, &measured)?,
            slower_imports,
            ticks,
        })
    }

    /// Every measured tick as a tab-separated table.
    pub fn table(&self) -> String {
        let mut table = "beat_tick\ton_the_beat\tunnamed\toff_the_beat\t\
                         answered_after_ms\tblocked_on_the_gpu_ms\tnot_run\tstill_written\n"
            .to_owned();
        for tick in &self.ticks {
            table.push_str(&format!(
                "{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{}\t{}\n",
                tick.beat_tick,
                tick.queue_submissions_on_the_beat,
                tick.queue_submissions_naming_nobody,
                claims::by_node(&tick.queue_submissions_off_the_beat),
                tick.answered_after_ms,
                tick.blocked_on_the_gpu_ms,
                tick.not_run.join(","),
                tick.versions_still_written.join(","),
            ));
        }
        table
    }
}

#[cfg(test)]
mod tests;
