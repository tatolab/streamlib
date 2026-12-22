// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::{
    CancelProjectActionToolResult, DescribeProjectActionToolResult, ReportPresentationToolResult,
    SetProjectClockScaleToolResult, SetProjectTimeHeldToolResult,
};

use super::worked_examples;
use super::{EVERY_SURFACE, EVERY_SURFACE_BUT_THE_AGENT_SURFACE};
use crate::control_operation::{
    ControlOperation, ControlOperationAgentToolListing, ControlOperationEffect,
    ControlOperationExample, ControlOperationExposure, ControlOperationGroup,
    ControlOperationStability,
};
use crate::control_operation_requests::{
    OneProjectActionRequest, ReportPresentationRequest, SetProjectClockScaleRequest,
    SetProjectTimeHeldRequest,
};

/// `describe_project_action`: describe one project action by its id: its state, its step and the project it reached.
pub struct DescribeProjectAction;

impl ControlOperation for DescribeProjectAction {
    type Request = OneProjectActionRequest;
    type Result = DescribeProjectActionToolResult;
    const METHOD_NAME: &'static str = "describe_project_action";
    const ONE_LINE_DOC: &'static str =
        "Describe one project action by its id: its state, its step and the project it reached.";
    const AGENT_USAGE_NOTE: &'static str = "Describe the project action `action`: its project, `kind` (`open`, `load`, `close`, `remove`, `delete`, `reload_at_start` or `make_venv_current`), `state` — `queued` behind the project's earlier actions, `in_progress` on its `step` (`reading_the_graph_documents`, `making_the_venv`, `starting`, `unloading`), `done`, `failed` with `failed_because`, or `canceled` by `cancel_project_action` — its `venv_sync`, what its latest uv sync of the project's `.venv` has done, read from uv's own lines from the moment uv starts and kept once it ends, `null` for an action that has not synced: its `phase` (`resolving`, `downloading`, `building`, `installing`, `installed`), `packages_resolved`, `packages_prepared` and `packages_installed` as uv counts them, `downloads_started` and `downloads_done` of the downloads uv names — only those over about a MiB — and under `packages` each package uv named, first named first, by `name`, `version` once uv names it, `kind` (`distribution` or `python_interpreter`), `state` (`downloading`, `downloaded`, `building`, `built`, `installed`, `uninstalled`) and `download_size_bytes` as uv states it; uv names no byte of a download as it arrives — and `projects`, the open project it reached, by `project_id` and `display_name`, with its `state` `running`, `failed` or `closed` once the action took it in. Followed live as the resource `streamlib://project-action/<action>`, which a `subscriptions/listen` naming it is sent `notifications/resources/updated` for each time the action changes. The runtime holds every queued and running action and the last 64 finished ones of each project; an older one is refused, its records still in the project's `logs`.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Running;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::DESCRIBE_PROJECT_ACTION);
}

/// `cancel_project_action`: cancel one project action that is still queued or under way.
pub struct CancelProjectAction;

impl ControlOperation for CancelProjectAction {
    type Request = OneProjectActionRequest;
    type Result = CancelProjectActionToolResult;
    const METHOD_NAME: &'static str = "cancel_project_action";
    const ONE_LINE_DOC: &'static str =
        "Cancel one project action that is still queued or under way.";
    const AGENT_USAGE_NOTE: &'static str = "Cancel the project action `action`, the only way an action ends early; nothing replaces or edits a queued one. A queued action is dropped from its project's queue, its pending mark taken off the project's record so the record stays as it was, and answers `canceled`. A running `open`, `load`, `reload_at_start` or `make_venv_current` answers `in_progress` and stops at the step it is on — a running uv sync is killed and a half-made `.venv` removed — then ends `canceled`: a project it was loading is recorded failed, and one it had not reached stays as recorded. Refused for a running `close`, `remove` or `delete`, whose unload has begun and cannot be cut short, which ends `done`; for an action already finished; and for one the runtime does not hold.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Running;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Destroys;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::CANCEL_PROJECT_ACTION);
}

/// `set_project_clock_scale`: run a started project's scaled clock at another scale from now on.
pub struct SetProjectClockScale;

impl ControlOperation for SetProjectClockScale {
    type Request = SetProjectClockScaleRequest;
    type Result = SetProjectClockScaleToolResult;
    const METHOD_NAME: &'static str = "set_project_clock_scale";
    const ONE_LINE_DOC: &'static str =
        "Run a started project's scaled clock at another scale from now on.";
    const AGENT_USAGE_NOTE: &'static str = "Run a started project's scaled clock at `scale` from now on: its project time carries on from where it stands, never jumping or running backwards, and every node's `ctx.time`, write stamps and continuous pace follow the new scale. While the project's time is held, a node's continuous pace follows the new scale at once, and `ctx.time` and write stamps stand where the hold landed and follow the new scale from the release. Above 1 the clock runs in steps of its `step_ns`, paced at the scale, behind the step barrier every node runs on; back at or under 1 it runs free again. Refused for a project on the real or a stepped clock, and for a scale above 1 while the project holds a node that paces itself (execution = manual) and is not paced by real time. Live only: the project's next load runs the clock its `tatolab-project.json` names.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Running;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::SET_PROJECT_CLOCK_SCALE);
}

/// `set_project_time_held`: hold an open project's time while every node keeps running, or
/// release it.
pub struct SetProjectTimeHeld;

impl ControlOperation for SetProjectTimeHeld {
    type Request = SetProjectTimeHeldRequest;
    type Result = SetProjectTimeHeldToolResult;
    const METHOD_NAME: &'static str = "set_project_time_held";
    const ONE_LINE_DOC: &'static str =
        "Hold an open project's time while every node keeps running, or release it.";
    const AGENT_USAGE_NOTE: &'static str = "Hold the project's time where it stands when `held` is true, or carry it on from where it was held when false. While it is held every node keeps running each frame: `ctx.time` and every write stamp stand at the project time the hold landed on, a continuous node keeps its pace and a node fed by a live device keeps writing new frames, and every input set, link and graph edit applies at once. The project still lists `running`, with `time_held` true. Released, project time carries on from where it stood, never jumping or running backwards, and from then on runs behind the clock's pace by the time it was held; on a real-time project that pace is the machine's clock, which runs on while its project time is held, so once released the project's time trails the machine's clock by the time it was held. The hold is recorded, so the project stays held across the runtime's restarts and a close and open of its project until it is released. Holding a held project or releasing one that runs changes nothing. Refused for a project that is not open.";
    const SINCE_CONTRACT_VERSION: u32 = 6;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Running;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::SET_PROJECT_TIME_HELD);
}

/// `report_presentation`: tell an open project when a presenter showed its picture, which drives
/// the beat of a project whose clock names a presenter.
pub struct ReportPresentation;

impl ControlOperation for ReportPresentation {
    type Request = ReportPresentationRequest;
    type Result = ReportPresentationToolResult;
    const METHOD_NAME: &'static str = "report_presentation";
    const ONE_LINE_DOC: &'static str =
        "Tell an open project when a presenter showed its picture, which may drive its beat.";
    const AGENT_USAGE_NOTE: &'static str = "Report that `presenter`, such as a viewer, showed a picture of the project at `presented_at_ns`, as its `sequence`th presentation. In a project whose clock names `\"beat_source\": \"presenter\"`, each presentation reported is one tick of the project's beat, at the time it was shown, so the project runs at the display's own rate and in phase with it; a gap in `sequence` is ticks skipped, counted and never caught up. A presenter reports each picture as it shows it, in order, and stops when it shows no more; its reports drive the beat from its first until it has reported none for four periods of the project's beat, when the beat's own timer carries on at the project's rate. One presenter drives the beat at a time. `beat` in the answer says how the report was taken: `driven_by_this_presenter`, `driven_by_another_presenter`, or `not_driven_by_presenters` for a project whose clock names no presenter, where nothing is to be reported. A report whose `sequence` is not after the presenter's last changes nothing. Refused for a project that is not open, for a nameless presenter and for a picture shown after its report was sent.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Running;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}
