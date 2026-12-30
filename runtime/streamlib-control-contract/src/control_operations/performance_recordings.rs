// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::{
    StartRecordingToolResult, StopRecordingToolResult,
};

use super::EVERY_SURFACE;
use super::worked_examples;
use crate::control_operation::{
    ControlOperation, ControlOperationAgentToolListing, ControlOperationEffect,
    ControlOperationExample, ControlOperationExposure, ControlOperationGroup,
    ControlOperationStability,
};
use crate::control_operation_requests::{StartRecordingRequest, StopRecordingRequest};

/// `start_recording`: record when each node of an open project runs, into a file Perfetto opens.
pub struct StartRecording;

impl ControlOperation for StartRecording {
    type Request = StartRecordingRequest;
    type Result = StartRecordingToolResult;
    const METHOD_NAME: &'static str = "start_recording";
    const ONE_LINE_DOC: &'static str =
        "Record when each node of an open project runs, into a file Perfetto opens.";
    const AGENT_USAGE_NOTE: &'static str = "Record the open project `project_id` from now on into a new file outside the project's folder, and answer at once with its `recording_id`, its `path` on the runtime's machine and `ends_by_itself_after_seconds`. Wait as long as you want to record, then call `stop_recording` with the `recording_id`, which saves it; one left alone ends and is saved by itself after `seconds`, 300 when absent. The file is Perfetto's own trace format: https://ui.perfetto.dev and Perfetto's `trace_processor` open it. It holds one track for each node that ran, under the project's, by the node's path of names, and on it one slice for each run, as long as the run took, with, for a run on a tick, `debug.tick` (its index), `debug.tick_counts` (`beat`, `step`, or `interval` for a node on an interval of its own) and `debug.beat_epoch` (raised each time what drives the beat changes), which a run started by a message as it arrives has not, and with `debug.thread_processor_time_ns` (the processor time its thread spent in it, left out on Windows) and `debug.node` (the node's UUID). A run is in the file when it both began and finished while recording. The runs of a node in a process of its own that dies while recording are in the file up to then. `stop_recording` answers how many events were lost before they reached the file. Refused while the project is being recorded, for a project not open, and for `seconds` outside 1 to 300.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::START_RECORDING);
}

/// `stop_recording`: stop a recording and answer its saved file.
pub struct StopRecording;

impl ControlOperation for StopRecording {
    type Request = StopRecordingRequest;
    type Result = StopRecordingToolResult;
    const METHOD_NAME: &'static str = "stop_recording";
    const ONE_LINE_DOC: &'static str = "Stop a recording and answer its saved file.";
    const AGENT_USAGE_NOTE: &'static str = "Stop the recording `recording_id` that `start_recording` began and answer once its file is saved: its `path` on the runtime's machine, `recorded_for_ms`, `events_recorded`, `events_lost` — runs handed over faster than the recording wrote them, which the file states too — and `ended_because`: `stopped`, `reached_its_limit` for one that ended by itself before this call, or `runtime_shut_down`. A recording that ended already answers the same each time. Refused for an id this runtime did not start since it last started, and for a recording whose file could not be written, naming why.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::STOP_RECORDING);
}
