// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;

use super::ProjectTransactionAuthorArgument;

/// `start_recording`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartRecordingRequest {
    /// The project, by the project id `list_open_projects` reports.
    #[schemars(
        description = "The project to record, by the project id `list_open_projects` reports; it is open."
    )]
    pub project_id: String,
    /// How long it records for when nothing stops it first.
    #[serde(default)]
    #[schemars(
        description = "How many seconds it records for when `stop_recording` does not end it first: from 1 to the longest `list_recordings` answers in `limits`, that longest when absent."
    )]
    pub seconds: Option<u32>,
    /// Whether it counts what the graphics card does in each pass.
    #[serde(default)]
    #[schemars(
        description = "Whether it counts what the graphics card does in each pass, such as the triangles drawn and how often its shaders ran, which slows the card a little; not when absent."
    )]
    pub count_graphics_work: bool,
    /// Whether it counts each mesh of a pass by itself too.
    #[serde(default)]
    #[schemars(
        description = "Whether it counts, as well as each pass, each mesh a pass draws by itself, for the passes of a node that names its meshes, as the one rendering a scene does. It draws in many parts what one draw drew, so the times of such a recording are not those of the project: take them from another. Not when absent."
    )]
    pub count_each_mesh: bool,
    /// Whether it adds up the numbers the shaders of a pass tell too.
    #[serde(default)]
    #[schemars(
        description = "Whether it adds up, as well as counting each pass, the numbers the pixel shader of a pass tells, as those rendering a scene tell how many lights they work out. Such a shader does more for each pixel, so the times of such a recording are not those of the project: take them from another. Not when absent."
    )]
    pub count_shader_numbers: bool,
}

/// `stop_recording`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StopRecordingRequest {
    /// The recording, by the id `start_recording` answered.
    #[schemars(
        description = "The recording, by the `recording_id` `start_recording` answered; one that ended by itself answers the same."
    )]
    pub recording_id: String,
}

/// `add_recording_marker`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddRecordingMarkerRequest {
    /// The recording, by the id `start_recording` answered.
    #[schemars(
        description = "The recording, by the `recording_id` `start_recording` answered; it is under way."
    )]
    pub recording_id: String,
    /// What the marker is called.
    #[schemars(
        description = "What the marker is called, not blank; the file holds its first 4,096 bytes."
    )]
    pub name: String,
    /// Who the marker is by.
    #[serde(default)]
    #[schemars(
        description = "Who the marker is by, as the file holds it. Omit it to be the agent the MCP client named in its `clientInfo`."
    )]
    pub author: Option<ProjectTransactionAuthorArgument>,
}

const RECORDING_ARGUMENT_DESCRIPTION: &str =
    "The recording, by the `recording_id` `list_recordings` lists.";

/// `list_recordings`' params, which name nothing.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListRecordingsRequest {}

/// `change_recording`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeRecordingRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// The name people know it by from now on.
    #[serde(default)]
    #[schemars(
        description = "The name people know it by from now on, not blank; the same as before when absent."
    )]
    pub name: Option<String>,
    /// Whether it is kept from now on.
    #[serde(default)]
    #[schemars(
        description = "`true` so it is never deleted to make room for another, `false` so it may be; as before when absent."
    )]
    pub is_kept: Option<bool>,
}

/// `export_recording`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportRecordingRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// The new file it is copied into.
    #[schemars(
        description = "The new file to copy it into, an absolute path on the runtime's machine whose folder is there; end it in `.pftrace`, which Perfetto opens."
    )]
    pub to: PathBuf,
}

/// `import_recording`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportRecordingRequest {
    /// The file it is copied from.
    #[schemars(
        description = "The recording's file, an absolute path on the runtime's machine, such as the `to` of an `export_recording` another runtime answered."
    )]
    pub from: PathBuf,
    /// The name people know it by.
    #[serde(default)]
    #[schemars(
        description = "The name people know it by here, not blank; the file's name without its extension when absent."
    )]
    pub name: Option<String>,
}

/// `delete_recording`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteRecordingRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
}

const ROWS_ARGUMENT_DESCRIPTION: &str =
    "The most to answer, from 1 to 1000; 20 when absent. `more` says whether there are others.";

/// `list_recorded_runs`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListRecordedRunsRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// The one node whose runs to list.
    #[serde(default)]
    #[schemars(
        description = "Only the runs of this node, by its `node` or its `node_id` as a run answers them; every node's when absent."
    )]
    pub node: Option<String>,
    /// The one tick whose runs to list.
    #[serde(default)]
    #[schemars(
        description = "Only the runs of this tick, by its index, in the order they began; every tick's, the longest first, when absent."
    )]
    pub tick: Option<i64>,
    /// The most runs to answer.
    #[serde(default)]
    #[schemars(range(min = 1), description = ROWS_ARGUMENT_DESCRIPTION)]
    pub at_most: Option<u32>,
}

/// `total_recorded_runs_by_node`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TotalRecordedRunsByNodeRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// The most nodes to answer.
    #[serde(default)]
    #[schemars(range(min = 1), description = ROWS_ARGUMENT_DESCRIPTION)]
    pub at_most: Option<u32>,
}

/// `total_recorded_blocks`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TotalRecordedBlocksRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// Where the stretch begins.
    #[serde(default)]
    #[schemars(
        description = "Where the stretch begins, in nanoseconds after the recording did; its start when absent."
    )]
    pub from_ns: Option<u64>,
    /// Where it ends.
    #[serde(default)]
    #[schemars(
        description = "Where the stretch ends, in nanoseconds after the recording began; the recording's end when absent."
    )]
    pub to_ns: Option<u64>,
    /// The most totals to answer.
    #[serde(default)]
    #[schemars(range(min = 1), description = ROWS_ARGUMENT_DESCRIPTION)]
    pub at_most: Option<u32>,
}

/// `total_recorded_meshes`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TotalRecordedMeshesRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// The one node whose meshes to total.
    #[serde(default)]
    #[schemars(
        description = "Only the meshes of this node, by its `node` or its `node_id` as a total answers them; every node's when absent."
    )]
    pub node: Option<String>,
    /// The one pass whose meshes to total.
    #[serde(default)]
    #[schemars(
        description = "Only the meshes the pass of this name drew, as a total's `pass` names it; every pass's when absent."
    )]
    pub pass: Option<String>,
    /// The most totals to answer.
    #[serde(default)]
    #[schemars(range(min = 1), description = ROWS_ARGUMENT_DESCRIPTION)]
    pub at_most: Option<u32>,
}

/// `total_recorded_shader_numbers`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TotalRecordedShaderNumbersRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// The one node whose numbers to total.
    #[serde(default)]
    #[schemars(
        description = "Only the numbers of this node's passes, by its `node` or its `node_id` as a total answers them; every node's when absent."
    )]
    pub node: Option<String>,
    /// The one pass whose numbers to total.
    #[serde(default)]
    #[schemars(
        description = "Only the numbers of the pass of this name, as a total's `pass` names it; every pass's when absent."
    )]
    pub pass: Option<String>,
    /// The most totals to answer.
    #[serde(default)]
    #[schemars(range(min = 1), description = ROWS_ARGUMENT_DESCRIPTION)]
    pub at_most: Option<u32>,
}

/// `compare_recordings`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareRecordingsRequest {
    /// The recording that is A, by id.
    #[schemars(
        description = "The recording that is A, by the `recording_id` `list_recordings` lists."
    )]
    pub recording_id_a: String,
    /// The recording that is B, by id.
    #[schemars(
        description = "The recording that is B, by the `recording_id` `list_recordings` lists."
    )]
    pub recording_id_b: String,
    /// The most of each list to answer.
    #[serde(default)]
    #[schemars(
        range(min = 1),
        description = "The most `times`, and the most of each list of `input_values`, to answer, from 1 to 1000; 20 when absent. `more_times` and `more` say whether there are others."
    )]
    pub at_most: Option<u32>,
}

/// `list_recorded_log_lines`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListRecordedLogLinesRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// Where the stretch begins.
    #[serde(default)]
    #[schemars(
        description = "Where the stretch begins, in nanoseconds after the recording did; its start when absent."
    )]
    pub from_ns: Option<u64>,
    /// Where it ends.
    #[serde(default)]
    #[schemars(
        description = "Where the stretch ends, in nanoseconds after the recording began; the recording's end when absent."
    )]
    pub to_ns: Option<u64>,
    /// The most lines to answer.
    #[serde(default)]
    #[schemars(range(min = 1), description = ROWS_ARGUMENT_DESCRIPTION)]
    pub at_most: Option<u32>,
}

/// `query_recording`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryRecordingRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// The query.
    #[schemars(
        description = "One SQL query that only reads, a `SELECT` or a `WITH` ending in one, in the SQLite dialect Perfetto's trace processor reads."
    )]
    pub sql: String,
    /// The most rows to answer.
    #[serde(default)]
    #[schemars(range(min = 1), description = ROWS_ARGUMENT_DESCRIPTION)]
    pub at_most: Option<u32>,
}

/// `read_recording_stretch`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadRecordingStretchRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// Where the stretch begins.
    #[serde(default)]
    #[schemars(
        description = "Where the stretch begins, in nanoseconds after the recording did; its start when absent."
    )]
    pub from_ns: Option<u64>,
    /// Where it ends.
    #[serde(default)]
    #[schemars(
        description = "Where the stretch ends, in nanoseconds after the recording began; the recording's end when absent."
    )]
    pub to_ns: Option<u64>,
    /// The one tick whose blocks to answer.
    #[serde(default)]
    #[schemars(
        description = "Only the blocks and points on a tick of this index, and no lines; everything when absent. The beat, the steps and a node's own interval may each have one: `tick_counts` and `beat_epoch` tell them apart."
    )]
    pub tick: Option<i64>,
    /// How many pixels wide the stretch is drawn.
    #[serde(default)]
    #[schemars(
        range(min = 1),
        description = "How many pixels wide the stretch is drawn: blocks thinner than one that begin in the same one are answered as one. Each by itself when absent."
    )]
    pub pixels: Option<u32>,
}

/// `read_recording_pictures`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadRecordingPicturesRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// The row of the node whose pictures to answer.
    #[serde(default)]
    #[schemars(
        description = "The node whose pictures to answer, by the index of its row in `read_recording_stretch`'s `rows`; the one the comp's picture leaves by when absent."
    )]
    pub row: Option<u32>,
}

/// `list_late_pictures`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListLatePicturesRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// The row of the node whose pictures to look at.
    #[serde(default)]
    #[schemars(
        description = "The node whose pictures to look at, by the index of its row, as `row` says in this answer or in `total_recorded_blocks`'; the one the comp's picture leaves by when absent."
    )]
    pub row: Option<u32>,
    /// How long after the one before a picture is late.
    #[serde(default)]
    #[schemars(
        description = "How many nanoseconds after the one before a picture is late, such as 25000000, one and a half times the gap at 60 pictures a second; one and a half times the recording's median gap when absent."
    )]
    pub late_after_ns: Option<u64>,
    /// The most pictures to answer.
    #[serde(default)]
    #[schemars(
        range(min = 1),
        description = "The most to answer, from 1 to 1000; 20 when absent. `late_picture_count` counts them all."
    )]
    pub at_most: Option<u32>,
}

/// `find_recorded_block`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FindRecordedBlockRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// What the block's name holds.
    #[schemars(
        description = "What the block's name holds, in letters of either case; at least one character that is no space."
    )]
    pub words: String,
    /// Which of those found to answer.
    #[serde(default)]
    #[schemars(
        range(min = 1),
        description = "Which of those found to answer, by when they began, the first being 1; when absent, the first `from_ns` says."
    )]
    pub number: Option<u32>,
    /// Where to look from.
    #[serde(default)]
    #[schemars(
        description = "Without `number`: answer the first that began at this many nanoseconds after the recording did or later, else the first of all; its start when absent."
    )]
    pub from_ns: Option<u64>,
}

/// `read_recorded_block`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadRecordedBlockRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
    /// The row the block is on.
    #[schemars(
        description = "The block's row, by its index in `read_recording_stretch`'s `rows`."
    )]
    pub row: u32,
    /// How many blocks of its row it is inside of.
    #[serde(default)]
    #[schemars(
        description = "How many blocks of its row the block is inside of, as `read_recording_stretch` answers it; none when absent."
    )]
    pub depth: u32,
    /// The first moment it may have begun at.
    #[schemars(
        description = "The earliest the block began, in nanoseconds after the recording did."
    )]
    pub from_ns: u64,
    /// The last moment it may have begun at.
    #[schemars(
        description = "The latest it began, so; the longest block that began from `from_ns` to then is answered."
    )]
    pub to_ns: u64,
}

/// `change_recording_limits`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeRecordingLimitsRequest {
    /// The most bytes every recording takes together.
    #[serde(default)]
    #[schemars(
        description = "The most bytes every recording takes together; as before when absent."
    )]
    pub most_bytes_in_all: Option<u64>,
    /// The longest one recording records for.
    #[serde(default)]
    #[schemars(
        range(min = 1),
        description = "The longest one recording records for, in seconds, at least 1; as before when absent."
    )]
    pub longest_seconds: Option<u32>,
    /// The bytes a recording leaves free on the disk.
    #[serde(default)]
    #[schemars(
        description = "The bytes a recording leaves free on the disk holding it; as before when absent."
    )]
    pub least_free_bytes: Option<u64>,
}

/// `subscribe_recording_changes`' params, which name nothing.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeRecordingChangesRequest {}
