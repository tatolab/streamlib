// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the benchmark reads of a run: each frame Scene Render drew and each inference a model ran,
//! from the window's recording; and, from the project's log, the form a model runs in and what the
//! engine writes of each frame program tick and each queue submission.

pub mod frame_program_ticks;
pub mod model_form;

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader};
use std::ops::Range;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

/// A stretch of time on the engine's monotonic clock, its end no earlier than its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    began_ns: u64,
    ended_ns: u64,
}

impl Span {
    /// The span from `began_ns` to `ended_ns`; `None` for one that ends before it begins.
    pub fn new(began_ns: u64, ended_ns: u64) -> Option<Self> {
        (ended_ns >= began_ns).then_some(Self { began_ns, ended_ns })
    }

    pub fn began_ns(&self) -> u64 {
        self.began_ns
    }

    pub fn ended_ns(&self) -> u64 {
        self.ended_ns
    }

    pub fn duration_ns(&self) -> u64 {
        self.ended_ns - self.began_ns
    }

    /// The time this span and `other` share.
    pub fn overlap_ns(&self, other: &Span) -> u64 {
        self.ended_ns
            .min(other.ended_ns)
            .saturating_sub(self.began_ns.max(other.began_ns))
    }
}

/// The measured window: the records taken from its start up to its end, on the clock they are
/// stamped with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredWindow(Range<u64>);

impl MeasuredWindow {
    /// The window from `start_ns` up to `end_ns`, refused when it is empty.
    pub fn new(start_ns: u64, end_ns: u64) -> Result<Self> {
        anyhow::ensure!(end_ns > start_ns, "the measured window is empty");
        Ok(Self(start_ns..end_ns))
    }

    /// Whether `host_ns` falls in the window.
    pub fn holds(&self, host_ns: u64) -> bool {
        self.0.contains(&host_ns)
    }

    pub fn start_ns(&self) -> u64 {
        self.0.start
    }

    pub fn end_ns(&self) -> u64 {
        self.0.end
    }

    pub fn duration_ms(&self) -> f64 {
        (self.0.end - self.0.start) as f64 / 1e6
    }

    /// The records of `records` taken in the window.
    pub fn select<'a, Record: TakenAtAMoment>(&self, records: &'a [Record]) -> Vec<&'a Record> {
        records
            .iter()
            .filter(|record| self.holds(record.host_ns()))
            .collect()
    }
}

/// A line of a project's `project.jsonl`.
#[derive(Deserialize)]
struct LogLine {
    host_ts: u64,
    message: String,
    node_run_id: Option<String>,
    #[serde(default)]
    attrs: BTreeMap<String, serde_json::Value>,
}

impl LogLine {
    fn parsed(line: &str) -> Result<Self> {
        serde_json::from_str(line).with_context(|| format!("a project log line: {line}"))
    }

    /// `line` as a log line, or `None` when its message is not `message`.
    fn of(line: &str, message: &str) -> Result<Option<Self>> {
        let parsed = Self::parsed(line)?;
        Ok((parsed.message == message).then_some(parsed))
    }
}

/// Something read of a run that belongs to the measured window by one moment.
pub trait TakenAtAMoment {
    /// The moment, in nanoseconds on the clock of what it was read from.
    fn host_ns(&self) -> u64;
}

/// A kind of record a node, or the engine, writes to the project's log, taken when the runtime
/// took it, on the Unix clock.
pub trait LogRecord: TakenAtAMoment + Sized {
    /// The message every record of this kind carries.
    const MESSAGE: &'static str;

    /// The record a line of `project.jsonl` holds, or `None` for any other record.
    fn from_log_line(line: &str) -> Result<Option<Self>>;
}

/// Where one frame's submission spent its time, in milliseconds; a part the recording does not
/// hold is `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SubmissionSplit {
    /// Building the frame's passes in Python: their list and the batch, up to its request leaving.
    pub pass_building_ms: Option<f64>,
    /// The round trip less the engine's handling: encoding, the socket each way, the engine's
    /// parse of the bytes, and the hand-offs between threads and waits on the GIL.
    pub wire_ms: Option<f64>,
    /// The engine decoding the parsed request into its typed op.
    pub parent_decode_ms: Option<f64>,
    /// The engine resolving the batch's kernels, bindings, geometry and attachments.
    pub binding_resolution_ms: Option<f64>,
    /// The engine recording the batch, until it hands it to the queue.
    pub recording_ms: Option<f64>,
    /// The submit, the submission queued behind other work, and the engine waking: its wait less the GPU's
    /// execution.
    pub queue_wait_ms: Option<f64>,
    /// The GPU's execution of the whole submission.
    pub gpu_execution_ms: Option<f64>,
    /// The engine's handling outside its decode, resolution, recording and wait: dispatching the
    /// op and its work after the wait.
    pub parent_other_ms: Option<f64>,
}

/// One part of a frame's submission: its name as the report prints it, and how to read it off a
/// split.
pub struct SubmissionPart {
    pub name: &'static str,
    pub read: fn(&SubmissionSplit) -> Option<f64>,
}

impl SubmissionSplit {
    /// Each part, in the order a submission spends them.
    pub const PARTS: [SubmissionPart; 8] = [
        SubmissionPart {
            name: "pass building",
            read: |split| split.pass_building_ms,
        },
        SubmissionPart {
            name: "wire and hand-off",
            read: |split| split.wire_ms,
        },
        SubmissionPart {
            name: "engine typed decode",
            read: |split| split.parent_decode_ms,
        },
        SubmissionPart {
            name: "binding resolution",
            read: |split| split.binding_resolution_ms,
        },
        SubmissionPart {
            name: "recording",
            read: |split| split.recording_ms,
        },
        SubmissionPart {
            name: "queue wait",
            read: |split| split.queue_wait_ms,
        },
        SubmissionPart {
            name: "GPU execution",
            read: |split| split.gpu_execution_ms,
        },
        SubmissionPart {
            name: "engine other",
            read: |split| split.parent_other_ms,
        },
    ];
}

/// One frame Scene Render drew.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameRecord {
    /// The Scene Render node's path of names, which tells two of a project apart.
    pub node_path: String,
    /// When the frame ended, from the recording's start.
    pub host_ns: u64,
    /// How long after the frame before it this one began; absent from a node's first frame.
    pub frame_period_ms: Option<f64>,
    pub whole_frame_ms: Option<f64>,
    pub cpu_ms_through_the_submit: Option<f64>,
    /// How long the engine blocked on the GPU's work for the node since the frame before: in the
    /// frame's submission, and in everything else the node asked of it.
    pub cpu_wait_ms: Option<f64>,
    /// Of `cpu_wait_ms`, how long the frame's own submission blocked the engine; absent from the
    /// records of a version that did not time it apart.
    pub blocked_in_its_submission_ms: Option<f64>,
    /// From just before the frame's submit until the engine answered it: a wait on the GPU where
    /// the answer waited for the submission to complete, the CPU's own time where it did not.
    pub submit_to_answer_ms: Option<f64>,
    /// How many of the node's frames were on the GPU when this one was answered.
    pub frames_in_flight: Option<u64>,
    /// The frame program's count of this frame. A tick dropped or refused takes a number and
    /// writes no record, so the numbers missing between two records are the ticks not run.
    pub frame_program_tick: Option<u64>,
    /// The GPU's time on the passes of the latest earlier frame whose times arrived with this one.
    pub gpu_ms: Option<f64>,
    /// The GPU's time on each older frame whose times arrived with this one too.
    pub gpu_ms_of_the_frames_before_the_latest: Vec<f64>,
    /// Where the frame's submission spent its time.
    pub submission_split: SubmissionSplit,
    /// When the frame's batch was sent and came back.
    pub submission: Option<Span>,
    /// The epoch of the frame program Scene Render ran the frame with, which rises each time it
    /// declares the program again; absent from a record of a Scene Render that names none.
    pub frame_program_epoch: Option<u64>,
}

impl FrameRecord {
    /// The GPU's time on every earlier frame whose times arrived with this one.
    pub fn gpu_ms_of_each_frame_arrived(&self) -> impl Iterator<Item = f64> + '_ {
        self.gpu_ms_of_the_frames_before_the_latest
            .iter()
            .copied()
            .chain(self.gpu_ms)
    }
}

impl TakenAtAMoment for FrameRecord {
    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

/// One frame's inference of a model node.
#[derive(Debug, Clone, PartialEq)]
pub struct InferenceRecord {
    pub model: String,
    /// The model node, named as a frame's Scene Render is.
    pub node_path: String,
    pub host_ns: u64,
    /// When the inference began and ended.
    pub ran: Span,
}

impl TakenAtAMoment for InferenceRecord {
    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

/// Every record of kind `Record` in `log`, a project's `project.jsonl`; none while the log is
/// not there yet.
pub fn records_in<Record: LogRecord>(log: &Path) -> Result<Vec<Record>> {
    let file = match std::fs::File::open(log) {
        Ok(file) => file,
        Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(refused) => {
            return Err(refused).with_context(|| format!("opening {}", log.display()));
        }
    };
    let mut records = Vec::new();
    let mut lines = BufReader::new(file);
    let mut line = String::new();
    loop {
        line.clear();
        // A line the runtime is still writing ends without a newline; it is read on the next pass.
        if lines.read_line(&mut line)? == 0 || !line.ends_with('\n') {
            break;
        }
        if line.contains(Record::MESSAGE)
            && let Some(record) = Record::from_log_line(&line)?
        {
            records.push(record);
        }
    }
    Ok(records)
}

#[cfg(test)]
mod tests;
