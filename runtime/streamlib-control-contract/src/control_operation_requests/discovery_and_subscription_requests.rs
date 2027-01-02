// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The params of the operations that describe the runtime, its open projects, logs and changes.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION;

/// What `graph`'s `comp` argument says.
pub const GRAPH_COMP_ARGUMENT_DESCRIPTION: &str = "The comp whose own level to export, by the asset UUID `list_comps` answers, or as `<project id>/<comp UUID>` when two open copies of a project hold it, or an open project's whole graph, by the project id `list_open_projects` reports, each comp it places with its nodes. Omit it for every open project's graph under the machine's name.";

/// `describe_runtime`'s params: none.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DescribeRuntimeRequest {}

/// `list_audio_capture_devices`' params: none.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListAudioCaptureDevicesRequest {}

/// `list_video_capture_devices`' params: none.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListVideoCaptureDevicesRequest {}

/// `list_open_projects`'s params: none.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListOpenProjectsRequest {}

/// `graph`'s params.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphRequest {
    /// The comp or open project whose graph to export; every open project's when absent.
    #[schemars(description = GRAPH_COMP_ARGUMENT_DESCRIPTION)]
    pub comp: Option<String>,
    /// Whether to leave out what each node holds inside it, its `components.contents`, which
    /// `read_node_contents` answers; false when absent.
    #[serde(default)]
    pub without_contents: bool,
}

/// `discover`'s params.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoverRequest {
    /// The contract version the client was built against; another version than the runtime's is
    /// refused naming the older side.
    pub contract_version: Option<u32>,
    /// The contract revision the client was built against, 0 when absent; a higher revision than
    /// the runtime's is refused naming the runtime as the older side.
    pub contract_revision: Option<u32>,
}

/// `subscribe_project_changes`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeProjectChangesRequest {
    /// The projects, by UUID, whose changes the connection is sent; refused when empty.
    pub projects: Vec<Uuid>,
}

/// `subscribe_graph_changes`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeGraphChangesRequest {
    /// The open projects, by project id, whose graph changes the connection is sent; refused when
    /// empty or when one is not loaded.
    pub projects: Vec<String>,
}

/// `subscribe_live_performance`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeLivePerformanceRequest {
    /// The open projects, by project id, whose live performance the connection is sent; refused
    /// when empty or when one is not loaded.
    pub projects: Vec<String>,
}

/// `subscribe_finished_pictures`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeFinishedPicturesRequest {
    /// The open project, by the project id `list_open_projects` reports; refused when it is not
    /// loaded.
    pub project_id: String,
    /// The node whose pictures the connection is sent, by its graph `id`.
    pub node: Uuid,
}

/// `read_past_hour`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadPastHourRequest {
    /// The open project, by the project id `list_open_projects` reports; refused when it is not
    /// loaded.
    pub project_id: String,
    /// The nodes to read, by their graph `id`.
    #[serde(default)]
    pub nodes: Vec<Uuid>,
    /// The wires to read, by the link ids `graph` gives.
    #[serde(default)]
    pub wires: Vec<String>,
}

/// `read_project_changes`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadProjectChangesRequest {
    /// The project's directory.
    #[schemars(description = PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION)]
    pub project_directory: PathBuf,
    /// The clock time to read every transaction since, however many, in milliseconds since 1970.
    /// Without it, the newest 64 are read.
    #[serde(default)]
    pub since_unix_ms: Option<u64>,
}

/// `read_node_contents`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadNodeContentsRequest {
    /// The open project, by the project id `list_open_projects` and `graph` report; refused when
    /// it is not loaded.
    pub project_id: String,
    /// The node, by the id `graph` lists it under, one inside a comp the project places too.
    pub node: Uuid,
}

/// `read_project_tick`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadProjectTickRequest {
    /// The open project, by the project id `list_open_projects` reports; refused when it is not
    /// loaded.
    pub project_id: String,
    /// The tick of the project's clock, as a picture's `tick` gives it.
    pub tick: i64,
    /// How many times the project's beat had changed by it, as the picture's `beat_epoch` gives it.
    pub beat_epoch: u64,
}

/// `subscribe_input_value_changes`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeInputValueChangesRequest {
    /// The open projects, by project id, whose input value changes the connection is sent;
    /// refused when empty or when one is not loaded.
    pub projects: Vec<String>,
}

/// `subscribe_project_log_records`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeProjectLogRecordsRequest {
    /// The projects, by absolute directory, whose new log records the connection is told of;
    /// refused when empty, or when one is relative or names no folder on this machine.
    pub project_directories: Vec<PathBuf>,
}

/// `subscribe_project_action_changes`' params, which name nothing.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeProjectActionChangesRequest {}

/// `logs`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogsRequest {
    /// The project, by absolute path.
    #[schemars(description = PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION)]
    pub project_directory: PathBuf,
    /// Only the records of one run of the project, by the project id it ran under.
    #[schemars(
        description = "Only the records of one run of the project, by the project id it ran under. Omit it for every record of the project, its loads' among them."
    )]
    pub project_id: Option<String>,
    /// Only the records of this project action, by its action id.
    #[schemars(description = "Only the records of this project action, by its action id.")]
    pub action: Option<String>,
    /// Return the records after this opaque cursor, the previous result's `next_after`.
    #[schemars(
        description = "Return the records after this opaque cursor, the previous result's `next_after`. Omit it for the oldest the project's log holds."
    )]
    pub after: Option<String>,
    /// Return no record at or past this opaque cursor.
    #[schemars(
        description = "Return no record at or past this opaque cursor, a `next_after` a result or a `project_log_records_written` notification answered: a page that reaches it answers it as `next_after`. Omit it to read to the log's end."
    )]
    pub until: Option<String>,
    /// The most records to return.
    #[schemars(
        range(min = 1),
        description = "The most records to return. Defaults to 256; a larger value than 4096 is clamped to it."
    )]
    pub count: Option<u32>,
}
