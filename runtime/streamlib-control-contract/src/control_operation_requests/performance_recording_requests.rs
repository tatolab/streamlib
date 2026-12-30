// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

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
        description = "How many seconds it records for when `stop_recording` does not end it first: 1 to 300, 300 when absent."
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
