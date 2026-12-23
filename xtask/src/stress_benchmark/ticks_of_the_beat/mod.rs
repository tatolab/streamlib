// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each tick of the beat cost a project one node of which reads the frames of a slower one,
//! such as a compositor over a 15 Hz mask: the queue submissions made for the tick, whether it was
//! held, and how often each of the slower node's frames was claimed.
//!
//! The engine logs each submission made on its own device with its number and the nodes whose work
//! it carries, but only a frame program's says which tick of the beat that is: a node's other
//! requests don't. So every node is on the beat unless the stress set names its type off it, and
//! what a node on the beat submits or waits for in any request is judged on the tick it answers
//! next. What nodes off the beat submit is only reported. A submission that names nobody, or whose
//! number is missing from the log, counts against every tick it can belong to. What a helper
//! submits on a device of its own is in no record read here.

mod claims;
mod nodes_of_the_run;
mod queue_submissions_placed;
mod ticks_in_the_trace;

use std::collections::BTreeMap;

use anyhow::Result;
use serde::Serialize;

use super::measurement::Spread;
use super::records::MeasuredWindow;
use super::records::frame_program_ticks::{
    FrameProgramTickAnsweredRecord, HelperProcessStartedRecord, HostWaitRecord,
    LogRecordsDroppedRecord, QueueSubmissionRecord,
};
use claims::{claims_on_each_version, queue_submissions_of_each_tick, ticks_held};
use ticks_in_the_trace::{
    claims_on_the_slower_frames, each_tick, the_slower_imports, ticks_measured,
};

/// The most queue submissions one tick of the beat may take.
pub const MOST_QUEUE_SUBMISSIONS_OF_A_TICK: u64 = 2;

/// The longest wait on the GPU that does not hold a tick: a wait on a fence already signaled is
/// timed too, at under a microsecond.
const WAIT_THAT_HOLDS_NO_TICK_MS: f64 = 0.1;

/// The records a run is read from, each kind over the whole run, in the log's order.
#[derive(Default)]
pub struct FrameProgramTickRecords {
    pub started: Vec<HelperProcessStartedRecord>,
    pub answered: Vec<FrameProgramTickAnsweredRecord>,
    pub submissions: Vec<QueueSubmissionRecord>,
    pub waits: Vec<HostWaitRecord>,
    pub dropped: Vec<LogRecordsDroppedRecord>,
}

/// An import whose frames come from a node slower than the beat.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct SlowerImport {
    /// The node reading the slower node's frames.
    pub reader: String,
    pub program_id: u64,
    /// The import's place among the program's imports.
    pub import: u64,
}

/// One tick of the beat, as the window's table lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TickOfTheBeat {
    pub beat_tick: i64,
    /// The submissions that carry work of a run on the tick, or that a node on the beat asked for
    /// in another request of it.
    pub queue_submissions_on_the_beat: u64,
    /// Those that name nobody and can belong to the tick.
    pub queue_submissions_naming_nobody: u64,
    /// Those the log lacks, by the numbers around them, that can belong to the tick.
    pub queue_submissions_missing_from_the_log: u64,
    /// Those made after the tick's for nodes off the beat, by the node; not judged.
    pub queue_submissions_off_the_beat: BTreeMap<String, u64>,
    /// The nodes whose frame program tick ran and submitted nothing.
    pub submitted_nothing: Vec<String>,
    /// The longest any node's frame program tick took to be answered.
    pub answered_after_ms: f64,
    /// The longest a request or tick of a node on the beat blocked an engine thread on the GPU.
    pub longest_wait_on_the_gpu_ms: f64,
    /// Each node's frame program tick that did not run, with its outcome.
    pub not_run: Vec<String>,
    /// The slower node's frames read while the GPU still wrote them.
    pub versions_still_written: Vec<String>,
}

impl TickOfTheBeat {
    /// The submissions judged against [`MOST_QUEUE_SUBMISSIONS_OF_A_TICK`].
    pub fn queue_submissions(&self) -> u64 {
        self.queue_submissions_on_the_beat
            + self.queue_submissions_naming_nobody
            + self.queue_submissions_missing_from_the_log
    }

    /// Whether the tick did not run, waited on the GPU, there or on an engine thread, or was
    /// answered later than the beat's interval, whatever the cause.
    fn was_held(&self, beat_interval_ms: f64) -> bool {
        !self.not_run.is_empty()
            || !self.versions_still_written.is_empty()
            || self.longest_wait_on_the_gpu_ms > WAIT_THAT_HOLDS_NO_TICK_MS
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
    /// The types of the nodes the stress set names off the beat, whose submissions are not judged.
    pub node_types_off_the_beat: Vec<String>,
}

/// Whether any tick of the beat was held.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TicksHeld {
    pub holds: bool,
    /// The slowest answered of the ticks held, or of them all when none was.
    pub worst_tick: TickOfTheBeat,
    pub answered_after: Spread,
    /// The longest wait on the GPU of any tick, and the tick.
    pub longest_wait_on_the_gpu_ms: f64,
    pub tick_of_the_longest_wait: i64,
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
    /// The reading of `records` over `window`, on a beat of one tick each `beat_interval_ms` that
    /// every node is on but those of `node_types_off_the_beat`; refused by name for what the
    /// records lack.
    pub fn of(
        records: &FrameProgramTickRecords,
        node_types_off_the_beat: &[String],
        window: &MeasuredWindow,
        beat_interval_ms: f64,
    ) -> Result<Self> {
        let dropped: u64 = records.dropped.iter().map(|record| record.dropped).sum();
        anyhow::ensure!(
            dropped == 0,
            "the runtime dropped {dropped} of the project's log records, so its ticks cannot be read"
        );
        let off_the_beat = records.nodes_off_the_beat(node_types_off_the_beat)?;
        let measured = ticks_measured(&records.answered, &off_the_beat, window, beat_interval_ms)?;
        let slower_imports = the_slower_imports(&records.answered, &measured)?;
        let claims = claims_on_the_slower_frames(&records.answered, &slower_imports);
        let ticks = each_tick(records, &off_the_beat, &slower_imports, &measured)?;
        Ok(Self {
            first_tick: *measured.start(),
            last_tick: *measured.end(),
            queue_submissions: queue_submissions_of_each_tick(&ticks, node_types_off_the_beat)?,
            held: ticks_held(&ticks, beat_interval_ms)?,
            claims_on_each_version: claims_on_each_version(claims, &measured)?,
            slower_imports,
            ticks,
        })
    }

    /// Every measured tick as a tab-separated table.
    pub fn table(&self) -> String {
        let mut table =
            "beat_tick\ton_the_beat\tunnamed\tmissing\toff_the_beat\tsubmitted_nothing\t\
                         answered_after_ms\tlongest_wait_on_the_gpu_ms\tnot_run\tstill_written\n"
                .to_owned();
        for tick in &self.ticks {
            table.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{:.3}\t{:.4}\t{}\t{}\n",
                tick.beat_tick,
                tick.queue_submissions_on_the_beat,
                tick.queue_submissions_naming_nobody,
                tick.queue_submissions_missing_from_the_log,
                claims::by_node(&tick.queue_submissions_off_the_beat),
                tick.submitted_nothing.join(","),
                tick.answered_after_ms,
                tick.longest_wait_on_the_gpu_ms,
                tick.not_run.join(","),
                tick.versions_still_written.join(","),
            ));
        }
        table
    }
}

#[cfg(test)]
mod tests;
