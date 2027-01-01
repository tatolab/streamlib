// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The records a reading of a project's ticks is made from: each frame program tick the engine
//! answered, each queue submission it made and each wait on the GPU it blocked on for a node, at
//! `debug`; the start of each node's helper process, which says the node's type; and the engine's
//! warning that it dropped records. One that lacks a field is refused by the field's name, never
//! read as if it said nothing.

use anyhow::{Context, Result};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::{LogLine, LogRecord, TakenAtAMoment};

/// What `RUST_LOG` must say for the engine to write every record read here.
pub const TRACING_FILTER_ADMITTING_FRAME_PROGRAM_TICKS: &str = "info,rmcp=warn,\
    streamlib::frame_program_compile=debug,streamlib::queue_submission=debug,\
    streamlib_engine::core::compiler::compiler_ops::subprocess_bridge::host_wait_on_the_gpu_logged=debug";

/// The op the engine logs a frame program tick's wait on the GPU under.
pub const FRAME_PROGRAM_TICK_OP: &str = "frame_program_tick";

/// The outcomes the engine logs for a tick whose work went to the queue.
const OUTCOMES_OF_A_TICK_THAT_RAN: [&str; 2] = ["Submitted", "Completed"];

/// A version of a frame another node wrote, as one import of a program reads it; logged as the
/// two, `[2,"mask#5"]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VersionOfAnImport {
    /// The import's place among the program's imports.
    pub import: u64,
    /// The version's surface id, which names its pool slot and generation.
    pub surface_id: String,
}

/// One frame program tick the engine answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameProgramTickAnsweredRecord {
    /// The node by its run id, as every record here names one.
    pub node: String,
    pub host_ns: u64,
    pub program_id: u64,
    /// The tick of the project's beat its node's run was on; `None` for a run on none.
    pub beat_tick: Option<i64>,
    /// From the tick being handed in to its answer, its collection's wait included.
    pub answered_after_us: u64,
    /// What became of the tick, as the engine names it.
    pub outcome: String,
    /// The versions the tick claimed; one whose claim it shared with an earlier tick is not here.
    pub imported_versions_claimed: Vec<VersionOfAnImport>,
    /// The versions the tick read whose writes the GPU had not completed as it picked them.
    pub imported_versions_still_written: Vec<VersionOfAnImport>,
}

impl FrameProgramTickAnsweredRecord {
    /// Whether the tick's work went to the queue, neither dropped nor refused.
    pub fn ran(&self) -> bool {
        OUTCOMES_OF_A_TICK_THAT_RAN.contains(&self.outcome.as_str())
    }
}

/// One queue submission made on the engine's device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueSubmissionRecord {
    pub host_ns: u64,
    /// Its number among the device's, on every queue; they rise by one.
    pub number: u64,
    /// The nodes whose work it carries, each with the tick of the project's beat its run was on;
    /// `None` for a run on none, and for a request that does not say, as none but a frame
    /// program's tick does. Empty where the engine names nobody.
    pub carries: Vec<(String, Option<i64>)>,
}

/// The engine's warning that it dropped records of the project's log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRecordsDroppedRecord {
    pub host_ns: u64,
    pub dropped: u64,
}

/// One request or frame program tick of a node that blocked an engine thread on the GPU.
#[derive(Debug, Clone, PartialEq)]
pub struct HostWaitRecord {
    pub node: String,
    pub host_ns: u64,
    /// What the node asked for.
    pub op: String,
    pub waited_ms: f64,
}

/// The start of a node's helper process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperProcessStartedRecord {
    pub node: String,
    pub host_ns: u64,
    /// The node's type, spelled as its comp document spells it.
    pub node_type: String,
}

impl LogLine {
    /// The field `name`, as `read` reads it; refused by its name when it is absent or of
    /// another kind.
    fn required<Value>(
        &self,
        name: &str,
        read: impl FnOnce(&serde_json::Value) -> Option<Value>,
    ) -> Result<Value> {
        self.attrs.get(name).and_then(read).with_context(|| {
            format!(
                "a record \"{}\" lacks the field `{name}`, so this runtime's ticks cannot be read",
                self.message
            )
        })
    }

    /// The node the record is of, by its run id.
    fn required_node(&self) -> Result<String> {
        self.node_run_id
            .clone()
            .with_context(|| format!("a record \"{}\" names no node", self.message))
    }
}

/// A field logged as JSON in a string.
fn json<Value: DeserializeOwned>(logged: &serde_json::Value) -> Option<Value> {
    serde_json::from_str(logged.as_str()?).ok()
}

/// A text field, owned.
fn text(logged: &serde_json::Value) -> Option<String> {
    logged.as_str().map(str::to_owned)
}

impl LogRecord for FrameProgramTickAnsweredRecord {
    const MESSAGE: &'static str = "a frame program's tick is answered";

    fn from_log_line(line: &str) -> Result<Option<Self>> {
        let Some(parsed) = LogLine::of(line, Self::MESSAGE)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            node: parsed.required("node", text)?,
            host_ns: parsed.host_ts,
            program_id: parsed.required("program_id", serde_json::Value::as_u64)?,
            // The engine leaves the field out of a tick on no tick of the beat.
            beat_tick: parsed
                .attrs
                .contains_key("beat_tick")
                .then(|| parsed.required("beat_tick", serde_json::Value::as_i64))
                .transpose()?,
            answered_after_us: parsed.required("answered_after_us", serde_json::Value::as_u64)?,
            outcome: parsed.required("outcome", text)?,
            imported_versions_claimed: parsed.required("imported_versions_claimed", json)?,
            imported_versions_still_written: parsed
                .required("imported_versions_still_written", json)?,
        }))
    }
}

impl TakenAtAMoment for FrameProgramTickAnsweredRecord {
    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

impl LogRecord for QueueSubmissionRecord {
    const MESSAGE: &'static str = "a queue submission is made";

    fn from_log_line(line: &str) -> Result<Option<Self>> {
        let Some(parsed) = LogLine::of(line, Self::MESSAGE)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            host_ns: parsed.host_ts,
            number: parsed.required("number", serde_json::Value::as_u64)?,
            carries: parsed.required("carries", json)?,
        }))
    }
}

impl TakenAtAMoment for QueueSubmissionRecord {
    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

impl LogRecord for LogRecordsDroppedRecord {
    /// The part of the message that is the same whatever the count, `dropped 12 log records`.
    const MESSAGE: &'static str = " log records";

    fn from_log_line(line: &str) -> Result<Option<Self>> {
        let parsed = LogLine::parsed(line)?;
        let counted = parsed
            .message
            .strip_prefix("dropped ")
            .and_then(|message| message.strip_suffix(Self::MESSAGE));
        Ok(counted
            .and_then(|count| count.parse().ok())
            .map(|dropped| Self {
                host_ns: parsed.host_ts,
                dropped,
            }))
    }
}

impl TakenAtAMoment for LogRecordsDroppedRecord {
    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

impl LogRecord for HostWaitRecord {
    const MESSAGE: &'static str = "host wait on the GPU";

    fn from_log_line(line: &str) -> Result<Option<Self>> {
        let Some(parsed) = LogLine::of(line, Self::MESSAGE)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            node: parsed.required_node()?,
            host_ns: parsed.host_ts,
            op: parsed.required("op", text)?,
            waited_ms: parsed.required("waited_ms", serde_json::Value::as_f64)?,
        }))
    }
}

impl TakenAtAMoment for HostWaitRecord {
    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

impl LogRecord for HelperProcessStartedRecord {
    const MESSAGE: &'static str = "helper process started";

    fn from_log_line(line: &str) -> Result<Option<Self>> {
        let Some(parsed) = LogLine::of(line, Self::MESSAGE)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            node: parsed.required_node()?,
            host_ns: parsed.host_ts,
            node_type: parsed.required("entrypoint", text)?,
        }))
    }
}

impl TakenAtAMoment for HelperProcessStartedRecord {
    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

#[cfg(test)]
mod tests;
