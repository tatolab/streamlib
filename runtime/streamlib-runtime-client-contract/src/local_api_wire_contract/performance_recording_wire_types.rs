// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The longest one recording records for, in seconds.
pub const LONGEST_RECORDING_SECONDS: u32 = 300;

/// The `start_recording` operation's result: a recording that began.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct StartRecordingToolResult {
    /// The recording's id, which `stop_recording` takes.
    pub recording_id: String,
    /// The project it is of.
    pub project_id: String,
    /// The file it is written to as it records, on the runtime's machine.
    pub path: PathBuf,
    /// How long after it began it ends by itself when nothing stops it first.
    pub ends_by_itself_after_seconds: u32,
}

/// The `stop_recording` operation's result: a recording that ended, saved whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct StopRecordingToolResult {
    /// The recording's id.
    pub recording_id: String,
    /// The project it is of.
    pub project_id: String,
    /// The file it is saved in, on the runtime's machine, which Perfetto opens.
    pub path: PathBuf,
    /// How long it recorded for.
    pub recorded_for_ms: u64,
    /// How many events it holds, a node's run being one.
    pub events_recorded: u64,
    /// How many events it lost, handed over faster than it wrote them.
    pub events_lost: u64,
    /// Why it ended.
    pub ended_because: WhyARecordingEndedOnTheWire,
}

/// Why a recording ended. The set grows: a value a client does not know reads as `other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(extend("x-may-grow" = true)))]
#[serde(rename_all = "snake_case")]
pub enum WhyARecordingEndedOnTheWire {
    /// It was asked to stop.
    Stopped,
    /// It reached the length it was started with.
    ReachedItsLimit,
    /// The runtime recording it shut down.
    RuntimeShutDown,
    /// A reason this client does not know; the runtime never sends it.
    // `#[serde(other)]` holds only on the last variant, so a new reason goes above this one.
    #[serde(other)]
    Other,
}

impl WhyARecordingEndedOnTheWire {
    /// The reason in the words the wire and the recording's file state it in.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::ReachedItsLimit => "reached_its_limit",
            Self::RuntimeShutDown => "runtime_shut_down",
            Self::Other => "other",
        }
    }
}
