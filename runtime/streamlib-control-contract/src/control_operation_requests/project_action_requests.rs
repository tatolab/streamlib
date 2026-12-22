// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The params of the operations on one project action, on a project's clock and on what drives
//! its beat.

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

/// `report_presentation`'s params: one picture of a project a presenter showed. Both times are
/// nanoseconds on one clock of the presenter's own that never runs backwards; the runtime reads
/// where that clock stands against its own off `sent_at_ns`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportPresentationRequest {
    /// The project, by the project id `list_open_projects` reports.
    #[schemars(
        description = "The project whose picture was shown, by the project id `list_open_projects` reports; it is open."
    )]
    pub project_id: String,
    /// The presenter, by a name only it goes by.
    #[schemars(
        description = "The presenter, by a name only it goes by for as long as it reports, with one clock and one sequence: a window that shows the project, however many of its pictures are in it."
    )]
    pub presenter: String,
    /// The presentation's place in the presenter's sequence, counting the ones it missed.
    #[schemars(
        description = "The presentation's place in the presenter's sequence, one more for each refresh of its display, the refreshes it missed counted: a gap is that many ticks of the beat skipped."
    )]
    pub sequence: u64,
    /// When the picture was shown.
    #[schemars(
        description = "When the picture was shown, in nanoseconds on the presenter's own clock, which never runs backwards; at or before `sent_at_ns`."
    )]
    pub presented_at_ns: i64,
    /// When this report was sent.
    #[schemars(
        description = "When this report was sent, in nanoseconds on the same clock as `presented_at_ns`."
    )]
    pub sent_at_ns: i64,
}
