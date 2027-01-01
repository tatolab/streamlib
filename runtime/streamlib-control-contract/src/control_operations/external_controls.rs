// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The operations on what a person moves or presses outside a project: MIDI devices, OSC, keys and
//! named events.

use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControlBindingTransactionToolResult, LearnExternalControlToolResult,
    ListExternalControlsToolResult, ReportExternalControlMoveToolResult, SetOscListeningToolResult,
    SetRemoteEventsToolResult,
};

use super::{EVERY_SURFACE, worked_examples};
use crate::control_operation::{
    ControlOperation, ControlOperationAgentToolListing, ControlOperationEffect,
    ControlOperationExample, ControlOperationExposure, ControlOperationGroup,
    ControlOperationStability,
};
use crate::control_operation_requests::{
    LearnExternalControlRequest, ListExternalControlsRequest, RemoveExternalControlBindingRequest,
    ReportExternalControlMoveRequest, SetExternalControlBindingRequest, SetOscListeningRequest,
    SetRemoteEventsRequest,
};

/// `list_external_controls`: list the MIDI devices connected, whether OSC is listened for, and a
/// project's bindings.
pub struct ListExternalControls;

impl ControlOperation for ListExternalControls {
    type Request = ListExternalControlsRequest;
    type Result = ListExternalControlsToolResult;
    const METHOD_NAME: &'static str = "list_external_controls";
    const ONE_LINE_DOC: &'static str =
        "List the MIDI devices connected, whether OSC is listened for, and a project's bindings.";
    const AGENT_USAGE_NOTE: &'static str = "`midi_devices` are the ones connected now, each by the name its system gives it: one that `sends` has controls to learn, and one that `takes` can show a value on a motor fader or a light. `midi_unavailable_because` says why this machine has no MIDI at all. `osc` is whether and where OSC messages are listened for; `not_listening_because` says why none is heard though it was turned on. With `project_directory`, `bindings` are that project's: `control_is_heard` says whether the control is connected or listened for now, and `input_does_not_follow_because` why the input does not move, such as that the project is not open, absent while it does.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::LIST_EXTERNAL_CONTROLS);
}

/// `learn_external_control`: wait for a person to move a control, and answer which one it was.
pub struct LearnExternalControl;

impl ControlOperation for LearnExternalControl {
    type Request = LearnExternalControlRequest;
    type Result = LearnExternalControlToolResult;
    const METHOD_NAME: &'static str = "learn_external_control";
    const ONE_LINE_DOC: &'static str =
        "Wait for a person to move a control, and answer which one it was.";
    const AGENT_USAGE_NOTE: &'static str = "Ask the person to turn a knob, move a fader or press a pad or a button, then call this: it answers the first `control` moved or pressed within `seconds`, `null` when none was. A knob or a fader is answered once it has moved a little, so one that only trembles is not. OSC messages are heard only once `set_osc_listening` turned them on, and a key or an event once a program reports it with `report_external_control_move`, as Studio does for its keys. Name the `project_directory` the control is for, so another project's keys and events are not taken for it. Nothing is changed. Nothing is heard from a MIDI device while `list_external_controls` says why MIDI is unavailable.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::LEARN_EXTERNAL_CONTROL);
}

/// `report_external_control_move`: press or let go of a key, or send an event, in one project.
pub struct ReportExternalControlMove;

impl ControlOperation for ReportExternalControlMove {
    type Request = ReportExternalControlMoveRequest;
    type Result = ReportExternalControlMoveToolResult;
    const METHOD_NAME: &'static str = "report_external_control_move";
    const ONE_LINE_DOC: &'static str =
        "Press or let go of a key, or send an event, in one open project.";
    const AGENT_USAGE_NOTE: &'static str = "Tell an open project that a key was pressed or let go, or that an event happened, such as a goal in a game. It moves what the project's bindings join to that `control`, as a MIDI control does, and answers each `learn_external_control` waiting. Report a key once with `position` 1 as it is pressed, never as it repeats, and once with 0 as it is let go; one never let go stays held. An event is sent once each time it happens. On one connection reports are taken in the order sent. Each move is a live value, never saved. Answers once it is taken, whether or not anything is joined to the control. Refused for a project that is not open, for a `position` outside 0 to 1, and for a MIDI control or an OSC address, which the runtime hears itself.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Running;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> =
        Some(worked_examples::REPORT_EXTERNAL_CONTROL_MOVE);
}

/// `set_osc_listening`: turn listening for OSC messages on or off.
pub struct SetOscListening;

impl ControlOperation for SetOscListening {
    type Request = SetOscListeningRequest;
    type Result = SetOscListeningToolResult;
    const METHOD_NAME: &'static str = "set_osc_listening";
    const ONE_LINE_DOC: &'static str = "Turn listening for OSC messages on or off.";
    const AGENT_USAGE_NOTE: &'static str = "OSC messages are not listened for until a person turns this on, so ask before you do. Messages come over UDP to `port`, from programs on this machine alone unless `from_other_machines`, which takes them from anyone on the network: OSC has no password. It holds from now on and across the runtime's restarts, for every project. Answers `osc` as it stands. Refused when the port cannot be listened on, such as one another program holds, leaving it as it was.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::SET_OSC_LISTENING);
}

/// `set_remote_events`: turn taking a project's events from other programs on or off.
pub struct SetRemoteEvents;

impl ControlOperation for SetRemoteEvents {
    type Request = SetRemoteEventsRequest;
    type Result = SetRemoteEventsToolResult;
    const METHOD_NAME: &'static str = "set_remote_events";
    const ONE_LINE_DOC: &'static str =
        "Turn taking a project's events from other programs on or off.";
    const AGENT_USAGE_NOTE: &'static str = "No project takes events from other programs until a person turns this on, so ask before you do. Once on, a program sends an event with one HTTP request, `POST http://<this machine>:<port>/events/<name>` with the header `Authorization: Bearer <token>`, and is answered 204. Only an event a binding of the open project names, or any while `learn_external_control` waits for a control of that project, is taken, and nothing else can be read or changed: 401 is a wrong token, 404 an event no binding names, 409 a project that is not open, and 429 more than 60 events a second. The `token` is the project's password: show it to the person alone, and never write it in a project's files. Programs on other machines are heard only with `from_other_machines`, over plain HTTP, so use it on a network the person trusts. It holds from now on and across the runtime's restarts; turning it off refuses every request at once, and so does removing or deleting the project. Once no project takes events, `from_other_machines` is off until it is asked for again. Answers `remote_events` as it stands, with the `token` while it is on. Refused when the port cannot be listened on, such as one another program holds, leaving it as it was.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::SET_REMOTE_EVENTS);
}

/// `set_external_control_binding`: join a control to an input or a named action of a
/// project.
pub struct SetExternalControlBinding;

impl ControlOperation for SetExternalControlBinding {
    type Request = SetExternalControlBindingRequest;
    type Result = ExternalControlBindingTransactionToolResult;
    const METHOD_NAME: &'static str = "set_external_control_binding";
    const ONE_LINE_DOC: &'static str =
        "Join a MIDI control, an OSC address, a key or an event to an input or a named action.";
    const AGENT_USAGE_NOTE: &'static str = "Join a control to an input or a named action, saved in the project as one transaction that undo reverses, and working as soon as the project is open. Take `control` from `learn_external_control`, or name a key or an event yourself. An action, such as `jump`, reaches every Action node that carries its name, so the graph is built on what a control means and the control can change. A knob or a fader suits `follow`, a button or a pad `toggle`, `hold` or `fire`. Setting a binding again under its UUID replaces it whole. One control may have many bindings, and one input many. A binding whose node or input the project no longer has is kept and moves nothing, and `list_external_controls` says so in `input_does_not_follow_because`; an input a wire feeds and a setting its node reads only as it starts do not follow. Each move is a live value, never saved. Answers the `binding` as the project saves it, with the `transaction` and the `commit`. Refused for a control there is none of, such as a MIDI channel 17, and for an action or an event with no name.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> =
        Some(worked_examples::SET_EXTERNAL_CONTROL_BINDING);
}

/// `remove_external_control_binding`: take a control off the input it moves.
pub struct RemoveExternalControlBinding;

impl ControlOperation for RemoveExternalControlBinding {
    type Request = RemoveExternalControlBindingRequest;
    type Result = ExternalControlBindingTransactionToolResult;
    const METHOD_NAME: &'static str = "remove_external_control_binding";
    const ONE_LINE_DOC: &'static str = "Take a control off the input it moves.";
    const AGENT_USAGE_NOTE: &'static str = "Take the binding away, as one transaction that undo reverses. The input keeps the value it has. Answers `binding` `null`, with the `transaction` and the `commit`. Refused for a UUID none of the project's bindings has.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> =
        Some(worked_examples::REMOVE_EXTERNAL_CONTROL_BINDING);
}
