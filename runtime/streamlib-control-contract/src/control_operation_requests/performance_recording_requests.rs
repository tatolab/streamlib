// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;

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

/// `delete_recording`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteRecordingRequest {
    /// The recording, by id.
    #[schemars(description = RECORDING_ARGUMENT_DESCRIPTION)]
    pub recording_id: String,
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
