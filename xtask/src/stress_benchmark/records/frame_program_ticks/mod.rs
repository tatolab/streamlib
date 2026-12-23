// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The records the engine writes of each frame program tick, at `debug`: each tick answered,
//! each collection of ticks submitted together, and each wait on the GPU a tick blocked on. A
//! record that lacks a field is refused by the field's name, never read as if it said nothing.

use anyhow::{Context, Result};

use super::{LogLine, LogRecord};

/// What `RUST_LOG` must say for the engine to write every record read here.
pub const TRACING_FILTER_ADMITTING_FRAME_PROGRAM_TICKS: &str = "info,rmcp=warn,\
    streamlib::frame_program_compile=debug,\
    streamlib_engine::core::compiler::compiler_ops::subprocess_bridge::host_wait_on_the_gpu_logged=debug";

/// The op the engine logs a frame program tick's wait on the GPU under.
const FRAME_PROGRAM_TICK_OP: &str = "frame_program_tick";

/// A claim a tick made on a version of a frame another node wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedVersionClaimed {
    /// The import's place among the program's imports.
    pub import: u64,
    /// The version's surface id, which names its pool slot and generation.
    pub surface_id: String,
}

/// One frame program tick the engine answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameProgramTickAnsweredRecord {
    pub node_run_id: String,
    pub host_ns: u64,
    pub program_id: u64,
    /// The tick of the project's beat its node's run was on; `None` for a run on none.
    pub beat_tick: Option<i64>,
    /// From the tick being handed in to its answer, its collection's wait included.
    pub answered_after_us: u64,
    /// Every queue submission the device had made as the tick was answered.
    pub queue_submissions_of_the_device: u64,
    /// The versions the tick claimed; one whose claim it shared with an earlier tick is not here.
    pub imported_versions_claimed: Vec<ImportedVersionClaimed>,
}

/// One collection of frame program ticks, submitted together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameProgramCollectionRecord {
    pub host_ns: u64,
    /// The node of each tick in it, by its run id.
    pub members: Vec<String>,
    /// The ticks of the project's beat its members' runs were on; none for a tick run alone, off
    /// the beat.
    pub beat_ticks: Vec<i64>,
}

/// One frame program tick that blocked an engine thread on the GPU.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameProgramTickWaitRecord {
    pub node_run_id: String,
    pub host_ns: u64,
    pub waited_ms: f64,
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
}

/// The list the engine logged as `[(2, "one"), (3, "other")]`.
fn numbered_names(logged: &serde_json::Value) -> Option<Vec<(u64, String)>> {
    let as_json = logged.as_str()?.replace('(', "[").replace(')', "]");
    serde_json::from_str(&as_json).ok()
}

/// The list the engine logged as `[7, 8]`.
fn whole_numbers(logged: &serde_json::Value) -> Option<Vec<i64>> {
    serde_json::from_str(logged.as_str()?).ok()
}

impl LogRecord for FrameProgramTickAnsweredRecord {
    const MESSAGE: &'static str = "a frame program's tick is answered";

    fn from_log_line(line: &str) -> Result<Option<Self>> {
        let Some(parsed) = LogLine::of(line, Self::MESSAGE)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            node_run_id: parsed.required("node", |node| node.as_str().map(str::to_owned))?,
            host_ns: parsed.host_ts,
            program_id: parsed.required("program_id", serde_json::Value::as_u64)?,
            // The engine leaves the field out of a tick on no tick of the beat.
            beat_tick: parsed
                .attrs
                .contains_key("beat_tick")
                .then(|| parsed.required("beat_tick", serde_json::Value::as_i64))
                .transpose()?,
            answered_after_us: parsed.required("answered_after_us", serde_json::Value::as_u64)?,
            queue_submissions_of_the_device: parsed
                .required("queue_submissions_of_the_device", serde_json::Value::as_u64)?,
            imported_versions_claimed: parsed
                .required("imported_versions_claimed", numbered_names)?
                .into_iter()
                .map(|(import, surface_id)| ImportedVersionClaimed { import, surface_id })
                .collect(),
        }))
    }

    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

impl LogRecord for FrameProgramCollectionRecord {
    const MESSAGE: &'static str = "a collection of frame program ticks compiles";

    fn from_log_line(line: &str) -> Result<Option<Self>> {
        let Some(parsed) = LogLine::of(line, Self::MESSAGE)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            host_ns: parsed.host_ts,
            members: parsed
                .required("members", numbered_names)?
                .into_iter()
                .map(|(_, node_run_id)| node_run_id)
                .collect(),
            beat_ticks: parsed.required("beat_ticks", whole_numbers)?,
        }))
    }

    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

impl LogRecord for FrameProgramTickWaitRecord {
    const MESSAGE: &'static str = "host wait on the GPU";

    fn from_log_line(line: &str) -> Result<Option<Self>> {
        let Some(parsed) = LogLine::of(line, Self::MESSAGE)? else {
            return Ok(None);
        };
        if parsed.required("op", |op| op.as_str().map(str::to_owned))? != FRAME_PROGRAM_TICK_OP {
            return Ok(None);
        }
        Ok(Some(Self {
            waited_ms: parsed.required("waited_ms", serde_json::Value::as_f64)?,
            host_ns: parsed.host_ts,
            node_run_id: parsed
                .node_run_id
                .context("a record of a tick's wait on the GPU names no node")?,
        }))
    }

    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

#[cfg(test)]
mod tests;
