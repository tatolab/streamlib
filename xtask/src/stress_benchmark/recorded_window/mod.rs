// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The measured window as the runtime records it, and the frames and inferences read out of the
//! recording: each frame from the block Scene Render times it as, with the engine's waits on the
//! GPU, its passes there and the values reported of it.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ChangeRecordingLimitsToolResult, ExportRecordingToolResult, ListRecordingsToolResult,
    MOST_ROWS_A_RECORDING_ANSWERS, StartRecordingToolResult, StopRecordingToolResult,
};

use super::own_runtime::RuntimeUnderItsOwnRoot;
use super::records::{FrameRecord, InferenceRecord, MeasuredWindow, Span, SubmissionSplit};

/// How long the project is recorded before the window begins and after it ends, so a frame, a wait
/// or a pass across either edge is whole in the recording.
const RECORDED_EITHER_SIDE_OF_THE_WINDOW: Duration = Duration::from_millis(500);

/// How much longer than asked for a recording may go on before it ends by itself.
const ENDS_BY_ITSELF_LATER_BY: Duration = Duration::from_secs(60);

/// The name a run's recording is copied under, beside its other results.
pub(super) const RECORDING_FILE_NAME: &str = "recording.pftrace";

/// The block Scene Render times each frame as, and the one inside it that hands the frame's passes
/// over.
const FRAME_BLOCK: &str = "whole frame";
pub(super) const PASSES_BLOCK: &str = "frame passes";

/// The block each model node of the stress projects times an inference as, which names the model.
const INFERENCE_BLOCKS: [&str; 2] = ["estimate depth", "segment body parts"];

/// The value Scene Render reports of a frame's submission, from its request leaving to its reply.
const SUBMISSION_VALUE: &str = "submission ms";
const RECORDING_COMMANDS_VALUE: &str = "submission, recording commands ms";
const BLOCKED_IN_ITS_SUBMISSION_VALUE: &str = "submission, blocked on the GPU ms";
const DECLARATIONS_VALUE: &str = "frame program declarations";
/// The frame program's count of the frame, reported of every frame drawn and of no other.
const TICKS_VALUE: &str = "frame program ticks";

/// The value Scene Render reports of each part of a submission it times.
const SPLIT_VALUES: [(&str, SetPart); 6] = [
    ("pass building ms", |split, ms| {
        split.pass_building_ms = Some(ms);
    }),
    ("submission, on the wire ms", |split, ms| {
        split.wire_ms = Some(ms);
    }),
    ("submission, decoding ms", |split, ms| {
        split.parent_decode_ms = Some(ms);
    }),
    ("submission, resolving bindings ms", |split, ms| {
        split.binding_resolution_ms = Some(ms);
    }),
    (RECORDING_COMMANDS_VALUE, |split, ms| {
        split.recording_ms = Some(ms);
    }),
    ("submission, other work ms", |split, ms| {
        split.parent_other_ms = Some(ms);
    }),
];

type SetPart = fn(&mut SubmissionSplit, f64);

/// The blocks nodes time, by node, name, when each began, how long it took and whether it raised.
const BLOCKS_SQL: &str = "\
    SELECT node.name, slice.name, slice.ts - trace_start(), slice.dur, \
      extract_arg(slice.arg_set_id, 'debug.raised') IS NOT NULL \
    FROM slice JOIN track ON slice.track_id = track.id \
      JOIN track AS node ON track.parent_id = node.id \
    WHERE track.name = 'blocks' AND slice.dur >= 0 AND slice.name IN \
      ('whole frame', 'frame passes', 'estimate depth', 'segment body parts') \
    ORDER BY slice.ts, slice.id";

/// The engine's waits on the GPU, by node, when each began and how long it took.
const WAITS_SQL: &str = "\
    SELECT node.name, slice.ts - trace_start(), slice.dur \
    FROM slice JOIN track ON slice.track_id = track.id \
      JOIN track AS node ON track.parent_id = node.id \
    WHERE track.name = 'waits on the graphics card' \
    ORDER BY slice.ts + slice.dur, slice.id";

/// The GPU's work for each tick of each node: when it began and finished, and the time on it. Only
/// a frame program's names its tick; a node's copies and uploads outside it are left out.
const GPU_WORK_SQL: &str = "\
    SELECT node.name, min(slice.ts) - trace_start(), \
      max(slice.ts + slice.dur) - trace_start() AS finished, sum(slice.dur) \
    FROM slice JOIN track ON slice.track_id = track.id \
      JOIN track AS node ON track.parent_id = node.id \
    WHERE track.name = 'graphics card' \
      AND extract_arg(slice.arg_set_id, 'debug.tick') IS NOT NULL \
    GROUP BY node.id, extract_arg(slice.arg_set_id, 'debug.beat_epoch'), \
      extract_arg(slice.arg_set_id, 'debug.tick') \
    ORDER BY finished, node.id";

/// The values nodes report, by node, name, when and what.
const VALUES_SQL: &str = "\
    SELECT node.name, track.name, counter.ts - trace_start(), counter.value \
    FROM counter JOIN track ON counter.track_id = track.id \
      JOIN track AS above ON track.parent_id = above.id \
      JOIN track AS node ON above.parent_id = node.id \
    WHERE above.name = 'values' AND (track.name IN \
      ('pass building ms', 'submission ms', 'frame program declarations', 'frame program ticks') \
      OR track.name GLOB 'submission, *') \
    ORDER BY counter.ts, counter.id";

/// How many of each node's frames are on the GPU, as each is handed over.
const FRAMES_IN_FLIGHT_SQL: &str = "\
    SELECT node.name, track.name, counter.ts - trace_start(), counter.value \
    FROM counter JOIN track ON counter.track_id = track.id \
      JOIN track AS node ON track.parent_id = node.id \
    WHERE track.name = 'frames in flight' \
    ORDER BY counter.ts, counter.id";

/// The stretches some events of were lost, by when each began and how long it is.
const EVENTS_LOST_SQL: &str = "\
    SELECT slice.ts - trace_start(), slice.dur \
    FROM slice JOIN track ON slice.track_id = track.id \
    WHERE track.name = 'events lost' ORDER BY slice.ts";

/// A block a node timed.
#[derive(Debug, Clone, Deserialize)]
pub(super) struct TimedBlock {
    node: String,
    name: String,
    began_ns: u64,
    lasted_ns: u64,
    raised: u8,
}

impl TimedBlock {
    fn ended_ns(&self) -> u64 {
        self.began_ns + self.lasted_ns
    }

    fn holds(&self, at_ns: u64) -> bool {
        (self.began_ns..=self.ended_ns()).contains(&at_ns)
    }
}

/// A wait of the engine on the GPU's work for a node.
#[derive(Debug, Clone, Deserialize)]
pub(super) struct WaitOnTheGpu {
    node: String,
    began_ns: u64,
    lasted_ns: u64,
}

/// The GPU's work for one tick of a node.
#[derive(Debug, Clone, Deserialize)]
pub(super) struct GpuWorkOfATick {
    node: String,
    began_ns: u64,
    finished_ns: u64,
    on_it_ns: u64,
}

/// A value a node reported.
#[derive(Debug, Clone, Deserialize)]
pub(super) struct ReportedValue {
    node: String,
    name: String,
    at_ns: u64,
    value: f64,
}

/// What the benchmark reads of a recording, each kind in the order it happened; times are from the
/// recording's start.
#[derive(Debug, Default)]
pub(super) struct RowsOfARecording {
    pub(super) blocks: Vec<TimedBlock>,
    pub(super) waits: Vec<WaitOnTheGpu>,
    pub(super) gpu_work: Vec<GpuWorkOfATick>,
    pub(super) values: Vec<ReportedValue>,
    pub(super) frames_in_flight: Vec<ReportedValue>,
}

/// A recording of a project over its measured window, ended and saved.
pub(super) struct SavedRecordingOfTheWindow {
    recording_id: String,
    began_at_unix_ms: u64,
    /// The window, from the recording's start.
    window: MeasuredWindow,
}

/// The measured window, and what the project drew and inferred over its recording.
pub(super) struct RecordedWindow {
    /// The window, from the recording's start.
    pub(super) window: MeasuredWindow,
    /// The same window by the clock the project's log is stamped with, early by the few
    /// milliseconds the runtime takes from making the recording's file to its start.
    pub(super) window_on_the_logs_clock: MeasuredWindow,
    pub(super) frames: Vec<FrameRecord>,
    pub(super) inferences: Vec<InferenceRecord>,
}

impl SavedRecordingOfTheWindow {
    /// Record `project_id` over a window `measured_for` long that starts shortly.
    pub(super) fn record(
        runtime: &RuntimeUnderItsOwnRoot,
        project_id: &str,
        measured_for: Duration,
    ) -> Result<Self> {
        let recorded_for = measured_for + 2 * RECORDED_EITHER_SIDE_OF_THE_WINDOW;
        let ends_by_itself_after_seconds = (recorded_for + ENDS_BY_ITSELF_LATER_BY).as_secs();
        let _limits: ChangeRecordingLimitsToolResult = runtime.call(
            "change_recording_limits",
            &serde_json::json!({ "longest_seconds": ends_by_itself_after_seconds }),
        )?;
        let started: StartRecordingToolResult = runtime.call(
            "start_recording",
            &serde_json::json!({
                "project_id": project_id,
                "seconds": ends_by_itself_after_seconds,
            }),
        )?;
        std::thread::sleep(recorded_for);
        let saved: StopRecordingToolResult = runtime.call(
            "stop_recording",
            &serde_json::json!({ "recording_id": started.recording_id }),
        )?;
        refuse_a_recording_ended_before(RECORDED_EITHER_SIDE_OF_THE_WINDOW + measured_for, &saved)?;
        let listed: ListRecordingsToolResult =
            runtime.call("list_recordings", &serde_json::json!({}))?;
        let starts_ns = u64::try_from(RECORDED_EITHER_SIDE_OF_THE_WINDOW.as_nanos())?;
        Ok(Self {
            began_at_unix_ms: listed
                .recordings
                .iter()
                .find(|listed| listed.recording_id == started.recording_id)
                .context("the recording just made is not listed")?
                .began_at_unix_ms,
            recording_id: started.recording_id,
            window: MeasuredWindow::new(
                starts_ns,
                starts_ns + u64::try_from(measured_for.as_nanos())?,
            )?,
        })
    }

    /// Read the recording, once it is copied into `out`; refused where it lost events in the
    /// window.
    pub(super) fn read(
        self,
        runtime: &RuntimeUnderItsOwnRoot,
        out: &Path,
    ) -> Result<RecordedWindow> {
        let _copied: ExportRecordingToolResult = runtime.call(
            "export_recording",
            &serde_json::json!({
                "recording_id": self.recording_id,
                "to": std::path::absolute(out)?.join(RECORDING_FILE_NAME),
            }),
        )?;
        let reader = RecordingReader {
            runtime,
            recording_id: &self.recording_id,
        };
        refuse_events_lost_in(&self.window, &reader.every_row(EVENTS_LOST_SQL)?)?;
        let rows = RowsOfARecording {
            blocks: reader.every_row(BLOCKS_SQL)?,
            waits: reader.every_row(WAITS_SQL)?,
            gpu_work: reader.every_row(GPU_WORK_SQL)?,
            values: reader.every_row(VALUES_SQL)?,
            frames_in_flight: reader.every_row(FRAMES_IN_FLIGHT_SQL)?,
        };
        let began_at_unix_ns = self.began_at_unix_ms * 1_000_000;
        rows.refuse_frames_it_does_not_count()?;
        Ok(RecordedWindow {
            window_on_the_logs_clock: MeasuredWindow::new(
                began_at_unix_ns + self.window.start_ns(),
                began_at_unix_ns + self.window.end_ns(),
            )?,
            window: self.window,
            frames: rows.frames(),
            inferences: rows.inferences(),
        })
    }
}

/// Refused when `saved` ended before the window did, `window_ends_after` its start, as one does with
/// the disk nearly full: what is measured of it would be of part of the window.
fn refuse_a_recording_ended_before(
    window_ends_after: Duration,
    saved: &StopRecordingToolResult,
) -> Result<()> {
    anyhow::ensure!(
        Duration::from_millis(saved.recorded_for_ms) >= window_ends_after,
        "the recording ended after {} ms, before the measured window did at {} ms: {:?}",
        saved.recorded_for_ms,
        window_ends_after.as_millis(),
        saved.ended_because
    );
    Ok(())
}

/// Refused when some of `lost`, the stretches events were lost on, are in `window` or the time
/// recorded before it, where a frame that ends in the window may have begun: a frame or a wait may
/// be missing there.
fn refuse_events_lost_in(window: &MeasuredWindow, lost: &[(u64, u64)]) -> Result<()> {
    let in_the_window = lost
        .iter()
        .filter(|(began_ns, lasted_ns)| {
            let frames_in_it_begin_from = window
                .start_ns()
                .saturating_sub(RECORDED_EITHER_SIDE_OF_THE_WINDOW.as_nanos() as u64);
            *began_ns < window.end_ns() && began_ns + lasted_ns > frames_in_it_begin_from
        })
        .count();
    anyhow::ensure!(
        in_the_window == 0,
        "the recording lost events on {in_the_window} stretch(es) of the measured window or just before it, so its \
         frames may be incomplete"
    );
    Ok(())
}

/// Asks the runtime about one saved recording.
struct RecordingReader<'runtime> {
    runtime: &'runtime RuntimeUnderItsOwnRoot,
    recording_id: &'runtime str,
}

/// The rows of one answer, and whether there are more.
#[derive(Deserialize)]
struct RowsAnswered<Row> {
    rows: Vec<Row>,
    more: bool,
}

impl RecordingReader<'_> {
    /// Every row `sql` answers, asked for as many at a time as an answer holds; `sql` puts them in
    /// an order that is the same each time.
    fn every_row<Row: DeserializeOwned>(&self, sql: &str) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        loop {
            let answered: RowsAnswered<Row> = self.runtime.call(
                "query_recording",
                &serde_json::json!({
                    "recording_id": self.recording_id,
                    "sql": format!("{sql} LIMIT -1 OFFSET {}", rows.len()),
                    "at_most": MOST_ROWS_A_RECORDING_ANSWERS,
                }),
            )?;
            rows.extend(answered.rows);
            if !answered.more {
                return Ok(rows);
            }
        }
    }
}

impl RowsOfARecording {
    /// Refuse the recording of a version whose Scene Render draws frames and counts none of them,
    /// which no frame could be read of.
    pub(super) fn refuse_frames_it_does_not_count(&self) -> Result<()> {
        anyhow::ensure!(
            self.values.iter().any(|value| value.name == TICKS_VALUE)
                || !self
                    .blocks
                    .iter()
                    .any(|block| block.name == PASSES_BLOCK && block.raised == 0),
            "the version measured is too old for this benchmark: its Scene Render draws frames and \
             its recording holds no `{TICKS_VALUE}`; measure it with its own checkout's benchmark"
        );
        Ok(())
    }

    /// Each frame every Scene Render drew, in the order they ended.
    pub(super) fn frames(&self) -> Vec<FrameRecord> {
        let mut blocks_of_each_node: BTreeMap<&str, BlocksOfASceneRender<'_>> = BTreeMap::new();
        for block in &self.blocks {
            let of_the_node = blocks_of_each_node.entry(&block.node).or_default();
            match block.name.as_str() {
                FRAME_BLOCK => of_the_node.frames.push(block),
                PASSES_BLOCK => of_the_node.passes.push(block),
                _ => {}
            }
        }
        let mut frames: Vec<FrameRecord> = blocks_of_each_node
            .iter()
            .flat_map(|(node, blocks)| self.frames_of(node, blocks))
            .collect();
        frames.sort_by_key(|frame| frame.host_ns);
        frames
    }

    fn frames_of(&self, node: &str, blocks: &BlocksOfASceneRender<'_>) -> Vec<FrameRecord> {
        let mut waits = of_node(&self.waits, node, |wait| &wait.node).peekable();
        let mut gpu_work = of_node(&self.gpu_work, node, |work| &work.node).peekable();
        let mut values = of_node(&self.values, node, |value| &value.node).peekable();
        let mut in_flight = of_node(&self.frames_in_flight, node, |count| &count.node).peekable();
        let mut passes = blocks.passes.iter().peekable();
        let mut frames: Vec<FrameRecord> = Vec::new();
        let mut began_before_ns = None;
        let mut waited_ns = 0;
        for frame in &blocks.frames {
            while passes
                .next_if(|block| block.began_ns < frame.began_ns)
                .is_some()
            {}
            let Some(handed_over) = passes.next_if(|block| frame.holds(block.ended_ns())) else {
                continue;
            };
            while let Some(wait) =
                waits.next_if(|wait| wait.began_ns + wait.lasted_ns <= handed_over.ended_ns())
            {
                waited_ns += wait.lasted_ns;
            }
            let mut record = FrameRecord {
                node_path: node.to_owned(),
                host_ns: frame.ended_ns(),
                frame_period_ms: began_before_ns
                    .map(|before| milliseconds(frame.began_ns - before)),
                whole_frame_ms: Some(milliseconds(frame.lasted_ns)),
                cpu_ms_through_the_submit: None,
                cpu_wait_ms: None,
                blocked_in_its_submission_ms: None,
                frames_in_flight: None,
                frame_program_tick: None,
                gpu_ms: None,
                gpu_ms_of_the_frames_before_the_latest: Vec::new(),
                submission_split: SubmissionSplit::default(),
                submission: None,
                frame_program_epoch: None,
            };
            while let Some(value) = values.next_if(|value| value.at_ns <= frame.ended_ns()) {
                if value.at_ns >= frame.began_ns {
                    record.take_the_value(value, handed_over.ended_ns());
                }
            }
            while let Some(count) = in_flight.next_if(|count| count.at_ns <= frame.ended_ns()) {
                if count.at_ns >= frame.began_ns {
                    record.frames_in_flight = Some(count.value as u64);
                }
            }
            if frame.raised != 0 || record.frame_program_tick.is_none() {
                continue;
            }
            record.cpu_wait_ms = Some(milliseconds(std::mem::take(&mut waited_ns)));
            began_before_ns = Some(frame.began_ns);
            // The GPU finishes a frame's passes after the frame, so what finished during this one
            // is an earlier frame's.
            while let Some(work) = gpu_work.next_if(|work| work.finished_ns <= frame.ended_ns()) {
                if let Some(earlier) = record.gpu_ms.replace(milliseconds(work.on_it_ns)) {
                    record.gpu_ms_of_the_frames_before_the_latest.push(earlier);
                }
                record.submission_split.gpu_execution_ms =
                    Some(milliseconds(work.finished_ns.saturating_sub(work.began_ns)));
            }
            frames.push(record);
        }
        frames
    }

    /// Each inference that did not raise, in the order they ended.
    pub(super) fn inferences(&self) -> Vec<InferenceRecord> {
        let mut inferences: Vec<InferenceRecord> = self
            .blocks
            .iter()
            .filter(|block| INFERENCE_BLOCKS.contains(&block.name.as_str()) && block.raised == 0)
            .filter_map(|block| {
                Some(InferenceRecord {
                    model: block.name.clone(),
                    node_path: block.node.clone(),
                    host_ns: block.ended_ns(),
                    ran: Span::new(block.began_ns, block.ended_ns())?,
                })
            })
            .collect();
        inferences.sort_by_key(|inference| inference.host_ns);
        inferences
    }
}

/// The blocks one node times its frames as, in the order they began.
#[derive(Default)]
struct BlocksOfASceneRender<'rows> {
    frames: Vec<&'rows TimedBlock>,
    passes: Vec<&'rows TimedBlock>,
}

impl FrameRecord {
    /// Take up `value`, reported of the frame, whose submission came back at `answered_ns`.
    fn take_the_value(&mut self, value: &ReportedValue, answered_ns: u64) {
        if value.name == SUBMISSION_VALUE {
            let took_ns = (value.value * 1e6) as u64;
            self.submission = Span::new(answered_ns.saturating_sub(took_ns), answered_ns);
        }
        if value.name == RECORDING_COMMANDS_VALUE {
            self.cpu_ms_through_the_submit = Some(value.value);
        }
        if value.name == BLOCKED_IN_ITS_SUBMISSION_VALUE {
            self.blocked_in_its_submission_ms = Some(value.value);
        }
        if value.name == TICKS_VALUE {
            self.frame_program_tick = Some(value.value as u64);
        }
        if value.name == DECLARATIONS_VALUE {
            self.frame_program_epoch = Some(value.value as u64);
        }
        if let Some((_, set)) = SPLIT_VALUES.iter().find(|(name, _)| *name == value.name) {
            set(&mut self.submission_split, value.value);
        }
    }
}

fn of_node<'rows, Row>(
    rows: &'rows [Row],
    node: &str,
    node_of: fn(&Row) -> &String,
) -> impl Iterator<Item = &'rows Row> {
    rows.iter().filter(move |row| node_of(row) == node)
}

fn milliseconds(ns: u64) -> f64 {
    ns as f64 / 1e6
}

#[cfg(test)]
mod tests;
