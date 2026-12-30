// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::ProjectBeat;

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
    /// The disk holding it had less free than the limits leave.
    DiskNearlyFull,
    /// The runtime recording it shut down.
    RuntimeShutDown,
    /// Its runtime was gone, or could write its file no longer, before it ended: the file holds
    /// what was written until then.
    Interrupted,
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
            Self::DiskNearlyFull => "disk_nearly_full",
            Self::RuntimeShutDown => "runtime_shut_down",
            Self::Interrupted => "interrupted",
            Self::Other => "other",
        }
    }
}

/// What the runtime holds its recordings to, which `change_recording_limits` changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct RecordingLimits {
    /// The most bytes every recording takes together: as one is saved past it, the oldest that
    /// are not kept are deleted.
    pub most_bytes_in_all: u64,
    /// The longest one recording records for, in seconds.
    pub longest_seconds: u32,
    /// The bytes a recording leaves free on the disk holding it: with less free, none starts and
    /// one under way ends.
    pub least_free_bytes: u64,
}

impl Default for RecordingLimits {
    fn default() -> Self {
        Self {
            most_bytes_in_all: 10_000_000_000,
            longest_seconds: 300,
            least_free_bytes: 1_000_000_000,
        }
    }
}

/// One recording in the runtime's recordings directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct SavedRecordingOnTheWire {
    /// The recording's id, which each operation on one recording takes.
    pub recording_id: String,
    /// The name people know it by: its comp's when it began, until it is renamed.
    pub name: String,
    /// Whether it is kept: never deleted to make room for another.
    pub is_kept: bool,
    /// The project it is of, by the project id it was open under.
    pub project_id: String,
    /// The project's name when it began.
    pub project_name: String,
    /// The comp's name when it began.
    pub comp_name: String,
    /// The rate of the project's beat when it began; absent for a project that was not running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<ProjectBeat>,
    /// The version of the runtime that made it.
    pub runtime_version: String,
    /// The graphics device the project ran on; absent when none was in use as it began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_device: Option<GraphicsDeviceOfARecording>,
    /// When it began, in milliseconds since 1970 began, UTC.
    pub began_at_unix_ms: u64,
    /// Its file, on the runtime's machine.
    pub path: PathBuf,
    /// How many bytes its file holds.
    pub bytes: u64,
    /// How it ended; absent while it is under way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<EndOfASavedRecording>,
}

/// The graphics device a recorded project ran on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphicsDeviceOfARecording {
    /// The device, as its driver names it.
    pub name: String,
    /// The driver and its version, in its own words.
    pub driver: String,
}

/// How a recording ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct EndOfASavedRecording {
    /// How long it recorded for.
    pub recorded_for_ms: u64,
    /// How many events it holds and lost; absent when it was `interrupted`, before they were
    /// counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events: Option<EventsOfASavedRecording>,
    /// Why it ended.
    pub because: WhyARecordingEndedOnTheWire,
}

/// The events of a recording, a node's run being one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct EventsOfASavedRecording {
    /// How many it holds.
    pub recorded: u64,
    /// How many it lost, handed over faster than it wrote them.
    pub lost: u64,
}

/// The `list_recordings` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ListRecordingsToolResult {
    /// Every recording, the latest first.
    pub recordings: Vec<SavedRecordingOnTheWire>,
    /// What the runtime holds them to.
    pub limits: RecordingLimits,
}

/// The `change_recording` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ChangeRecordingToolResult {
    /// The recording as it stands now.
    pub recording: SavedRecordingOnTheWire,
}

/// The `export_recording` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ExportRecordingToolResult {
    /// The recording's id.
    pub recording_id: String,
    /// The copy, on the runtime's machine.
    pub path: PathBuf,
    /// How many bytes it holds.
    pub bytes: u64,
    /// What whoever is handed the copy can read in it.
    pub notice: String,
}

/// The `delete_recording` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct DeleteRecordingToolResult {
    /// The id of the recording that is gone.
    pub recording_id: String,
}

/// The `change_recording_limits` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ChangeRecordingLimitsToolResult {
    /// The limits as they stand now.
    pub limits: RecordingLimits,
}
