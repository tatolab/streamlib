// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The params of the operations on one project action and on a project's clock.

use schemars::JsonSchema;
use serde::Deserialize;

/// What `action` says where it names a project action.
pub const PROJECT_ACTION_ARGUMENT_DESCRIPTION: &str =
    "The project action, by the action id a tool that queues one answered.";

/// The params of an operation on one project action, named by its id.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OneProjectActionRequest {
    /// The project action's id.
    #[schemars(description = PROJECT_ACTION_ARGUMENT_DESCRIPTION)]
    pub action: String,
}

/// What a project action's `project_id` argument says.
pub const PROJECT_ACTION_PROJECT_ARGUMENT_DESCRIPTION: &str =
    "The project, by the project id `list_open_projects` reports: open, or recorded and not open.";

/// `set_project_clock_scale`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetProjectClockScaleRequest {
    /// The project, by the project id `list_open_projects` reports.
    #[schemars(description = PROJECT_ACTION_PROJECT_ARGUMENT_DESCRIPTION)]
    pub project_id: String,
    /// Project seconds per machine second from now on.
    #[schemars(
        description = "Project seconds per machine second from now on: 0.5 runs the project at half speed, 1 at real time. A finite number greater than zero, at most 1."
    )]
    pub scale: f64,
}

/// `set_project_time_held`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetProjectTimeHeldRequest {
    /// The project, by the project id `list_open_projects` reports.
    #[schemars(
        description = "The project, by the project id `list_open_projects` reports; it is open."
    )]
    pub project_id: String,
    /// Whether its time is held from now on.
    #[schemars(
        description = "True holds the project's time where it stands while every node keeps running; false carries it on from where it was held."
    )]
    pub held: bool,
}
