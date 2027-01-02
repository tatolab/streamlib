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
    /// Whether it counts what the graphics card does in each pass.
    pub counts_graphics_work: bool,
    /// Whether it counts each mesh of a pass by itself too.
    #[serde(default)]
    pub counts_each_mesh: bool,
    /// Whether it adds up the numbers the shaders of a pass tell too.
    #[serde(default)]
    pub counts_shader_numbers: bool,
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

/// The `add_recording_marker` operation's result: a marker added to a recording under way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct AddRecordingMarkerToolResult {
    /// The recording's id.
    pub recording_id: String,
    /// The marker's name.
    pub name: String,
    /// How many nanoseconds after the recording began it is at.
    pub after_ns: u64,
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
    /// The installed packages its project's nodes come from, by name, as the project loaded them;
    /// absent where they are not known: an earlier version made it, or the load could not read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packages: Option<Vec<PackageOfARecording>>,
    /// The graphics device the project ran on; absent when none was in use as it began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_device: Option<GraphicsDeviceOfARecording>,
    /// Whether it counts what the graphics card does in each pass.
    #[serde(default)]
    pub counts_graphics_work: bool,
    /// Whether it counts each mesh of a pass by itself too, which `total_recorded_meshes` answers.
    #[serde(default)]
    pub counts_each_mesh: bool,
    /// Whether it adds up the numbers the shaders of a pass tell too, which
    /// `total_recorded_shader_numbers` answers.
    #[serde(default)]
    pub counts_shader_numbers: bool,
    /// When it began, in milliseconds since 1970 began, UTC.
    pub began_at_unix_ms: u64,
    /// Its file, on the runtime's machine.
    pub path: PathBuf,
    /// How many bytes its file holds.
    pub bytes: u64,
    /// What it holds so far, as of its latest write, ten a second; absent once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub so_far: Option<RecordingUnderWaySoFar>,
    /// How it ended; absent while it is under way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<EndOfASavedRecording>,
}

/// An installed package that a recorded project's nodes come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PackageOfARecording {
    /// Its name, such as `tatolab-scene`.
    pub name: String,
    /// Its installed version.
    pub version: String,
    /// The Git commit it was installed from, or for one run from `folder` itself, which an editable
    /// install is, the commit that was on as the project loaded it; absent when neither is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Whether `folder` held changes that `commit` does not.
    #[serde(default)]
    pub changed_since_its_commit: bool,
    /// The folder on the runtime's machine it was installed from; absent for any other. With no
    /// `commit`, or with changes since it, what its code was is not told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
}

/// What a recording under way holds so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct RecordingUnderWaySoFar {
    /// How long it has recorded for.
    pub recorded_for_ms: u64,
    /// How many events it holds and lost.
    pub events: EventsOfASavedRecording,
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
    /// What the graphics card said of itself in it, read about once a second; absent where it said
    /// nothing, for one interrupted, and for one an earlier version made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_card: Option<GraphicsCardDuringARecording>,
    /// How much it tells of when the project's threads were on a processor core; absent for one
    /// interrupted, and for one an earlier version made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads_on_cores: Option<HowThreadsWereSeenOnTheirCores>,
}

/// How much a recording tells of when the project's threads were on a processor core. The set
/// grows: a value a client does not know reads as `other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(extend("x-may-grow" = true)))]
#[serde(rename_all = "snake_case")]
pub enum HowThreadsWereSeenOnTheirCores {
    /// Each time each thread that ran a node went on a core or off one.
    AtEachSwitch,
    /// So for some of the threads; the system refused the rest.
    AtEachSwitchOfSome,
    /// Only the core each run began on and the one it ended on: the system lets an ordinary user
    /// see no more.
    AsEachRunBeganAndEnded,
    /// Something this client does not know; the runtime never sends it.
    // `#[serde(other)]` holds only on the last variant, so a new one goes above this one.
    #[serde(other)]
    Other,
}

impl HowThreadsWereSeenOnTheirCores {
    /// It in the words the wire and the recording's file state it in.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AtEachSwitch => "at_each_switch",
            Self::AtEachSwitchOfSome => "at_each_switch_of_some",
            Self::AsEachRunBeganAndEnded => "as_each_run_began_and_ended",
            Self::Other => "other",
        }
    }
}

/// What a graphics card said of itself in a recording, every program's work on it together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphicsCardDuringARecording {
    /// The clock of its graphics cores, in MHz; absent for a card that does not give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_mhz: Option<LowestAndHighestReading>,
    /// Its temperature, in degrees Celsius; absent for a card that does not give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_celsius: Option<LowestAndHighestReading>,
}

/// The lowest and the highest something was read as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LowestAndHighestReading {
    /// The lowest.
    pub lowest: u32,
    /// The highest.
    pub highest: u32,
}

/// The events of a recording, a node's run being one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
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

/// The `import_recording` operation's result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ImportRecordingToolResult {
    /// The recording as it is saved here, under an id of its own.
    pub recording: SavedRecordingOnTheWire,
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

/// The most rows one question of a recording is answered with.
pub const MOST_ROWS_A_RECORDING_ANSWERS: u32 = 1_000;

/// What the index of a run's tick counts. The set grows: a value a client does not know reads as
/// `other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(extend("x-may-grow" = true)))]
#[serde(rename_all = "snake_case")]
pub enum WhatARecordedTickCountsOnTheWire {
    /// The project's beat.
    Beat,
    /// The project's steps.
    Step,
    /// The node's own interval.
    Interval,
    /// Something this client does not know; the runtime never sends it.
    // `#[serde(other)]` holds only on the last variant, so a new one goes above this one.
    #[serde(other)]
    Other,
}

impl WhatARecordedTickCountsOnTheWire {
    /// What it counts in the words the wire and the recording's file state it in.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Beat => "beat",
            Self::Step => "step",
            Self::Interval => "interval",
            Self::Other => "other",
        }
    }

    /// The number a block of `read_recording_stretch` states it by, 0 standing for no tick.
    pub fn number_in_a_stretch(self) -> u8 {
        match self {
            Self::Beat => 1,
            Self::Step => 2,
            Self::Interval => 3,
            Self::Other => u8::MAX,
        }
    }
}

/// One run of a node in a recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct RecordedRun {
    /// The node's path of names.
    pub node: String,
    /// The node's UUID; absent for one with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// The index of the tick it was for; absent, with the two after it, for a run on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick: Option<i64>,
    /// What the tick counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick_counts: Option<WhatARecordedTickCountsOnTheWire>,
    /// Raised each time what drives the beat changes, which counts its ticks anew.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat_epoch: Option<u64>,
    /// How long after the recording began it began.
    pub began_after_ns: u64,
    /// How long it took.
    pub lasted_ns: u64,
    /// The processor time its thread spent in it; absent where the platform measures none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_processor_time_ns: Option<u64>,
}

/// The `list_recorded_runs` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ListRecordedRunsToolResult {
    /// The runs, the longest first, or those of one tick in the order they began.
    pub runs: Vec<RecordedRun>,
    /// Whether there are more than were asked for.
    pub more: bool,
}

/// Every run of one node in a recording together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct RecordedRunsOfANode {
    /// The node's path of names.
    pub node: String,
    /// The node's UUID; absent for one with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// How many times it ran.
    pub runs: u64,
    /// How long its runs took in all.
    pub lasted_ns_in_all: u64,
    /// How long a run took on average.
    pub mean_lasted_ns: u64,
    /// How long the longest took.
    pub longest_lasted_ns: u64,
    /// The processor time its threads spent in them; absent where the platform measures none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_processor_time_ns_in_all: Option<u64>,
}

/// The `total_recorded_runs_by_node` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct TotalRecordedRunsByNodeToolResult {
    /// Each node, the one whose runs took longest in all first.
    pub nodes: Vec<RecordedRunsOfANode>,
    /// Whether there are more than were asked for.
    pub more: bool,
}

/// One value a query of a recording answered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum CellOfARecordingQuery {
    /// A whole number.
    Integer(i64),
    /// Any other number.
    Number(f64),
    /// A text, with no control character.
    Text(String),
}

/// The `query_recording` operation's result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct QueryRecordingToolResult {
    /// The name of each column.
    pub columns: Vec<String>,
    /// Each row's values, one for each column, `null` for none.
    pub rows: Vec<Vec<Option<CellOfARecordingQuery>>>,
    /// Whether there are more than were asked for.
    pub more: bool,
}
