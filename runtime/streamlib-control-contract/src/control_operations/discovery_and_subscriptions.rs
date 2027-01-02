// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::{
    DescribeRuntimeToolResult, GraphToolResult, ListAudioCaptureDevicesToolResult,
    ListOpenProjectsToolResult, ListVideoCaptureDevicesToolResult, LogsToolResult,
    ProjectTransactionsResourceContents, ReadNodeContentsToolResult, ReadPastHourToolResult,
    ReadProjectTickToolResult,
};

use super::worked_examples;
use super::{EVERY_SURFACE, EVERY_SURFACE_BUT_THE_AGENT_SURFACE};
use crate::control_operation::{
    ControlOperation, ControlOperationAgentToolListing, ControlOperationEffect,
    ControlOperationExample, ControlOperationExposure, ControlOperationGroup,
    ControlOperationStability,
};
use crate::control_operation_requests::{
    DescribeRuntimeRequest, DiscoverRequest, GraphRequest, ListAudioCaptureDevicesRequest,
    ListOpenProjectsRequest, ListVideoCaptureDevicesRequest, LogsRequest, ReadNodeContentsRequest,
    ReadPastHourRequest, ReadProjectChangesRequest, ReadProjectTickRequest,
    SubscribeFinishedPicturesRequest, SubscribeGraphChangesRequest,
    SubscribeInputValueChangesRequest, SubscribeLivePerformanceRequest,
    SubscribeProjectActionChangesRequest, SubscribeProjectChangesRequest,
    SubscribeProjectLogRecordsRequest,
};
use crate::control_operation_results::{
    DiscoverResult, SubscribeFinishedPicturesResult, SubscribeGraphChangesResult,
    SubscribeInputValueChangesResult, SubscribeLivePerformanceResult,
    SubscribeProjectActionChangesResult, SubscribeProjectChangesResult,
    SubscribeProjectLogRecordsResult,
};

/// `discover`: the contract a runtime serves, which a client checks before any other call.
pub struct Discover;

impl ControlOperation for Discover {
    type Request = DiscoverRequest;
    type Result = DiscoverResult;
    const METHOD_NAME: &'static str = "discover";
    const ONE_LINE_DOC: &'static str = "Answer the contract version and revision this runtime serves, its version and build id, and every method it serves.";
    const AGENT_USAGE_NOTE: &'static str = "Answer `contract_version` and `contract_revision`, the contract this runtime serves, its `runtime_version` and `build_id`, and `operations`, every method it serves. A client sends the `contract_version` and `contract_revision` it was built against; another version, or a higher revision, is refused with error 3, whose data names the `older_side` to update, and the client is not served.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `subscribe_project_changes`: the connection is sent each change on some projects' feeds.
pub struct SubscribeProjectChanges;

impl ControlOperation for SubscribeProjectChanges {
    type Request = SubscribeProjectChangesRequest;
    type Result = SubscribeProjectChangesResult;
    const METHOD_NAME: &'static str = "subscribe_project_changes";
    const NEEDS_A_CONNECTION_THAT_STAYS_OPEN: bool = true;
    const ONE_LINE_DOC: &'static str = "Send this connection a `project_changed` notification for each change on the named projects' feeds.";
    const AGENT_USAGE_NOTE: &'static str = "Subscribe the connection to the change feeds of `projects`, by UUID: from then on, each transaction applied to one, each action the runtime refuses on one, each media facts read it finishes, each making current of its `.venv` (`venv_made_current`) and each burst of files changed in its folder, an editor's saves among them, named under `files`, is sent as a `project_changed` notification, whoever made it, until the connection closes. A connection that falls behind, or a project whose folder changed in ways the OS did not name, is sent `missed`, and the client reads the change feed and lists the project's files and node types again. Served only on a connection that stays open; refused for an empty `projects`. Answers every project the connection is subscribed to.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `subscribe_project_log_records`: the connection is told each time some projects' logs have new
/// records.
pub struct SubscribeProjectLogRecords;

impl ControlOperation for SubscribeProjectLogRecords {
    type Request = SubscribeProjectLogRecordsRequest;
    type Result = SubscribeProjectLogRecordsResult;
    const METHOD_NAME: &'static str = "subscribe_project_log_records";
    const NEEDS_A_CONNECTION_THAT_STAYS_OPEN: bool = true;
    const ONE_LINE_DOC: &'static str = "Send this connection each new record of the named projects' logs as `project_log_records_written` notifications.";
    const AGENT_USAGE_NOTE: &'static str = "Subscribe the connection to the logs of the projects in `project_directories`, each an absolute path: from then on, each time the runtime writes new records to one's log, which it does at most every 100 ms, `project_log_records_written` carries them, at most 500 to a notification, naming its `project_directory` as the connection spelled it. Each notification's `after` is the previous one's `next_after`, starting at the log's end as the project is subscribed; a client that read the log with `logs` to another cursor reads `logs` from its cursor `until` the notification's `next_after` instead, and appends the notifications after that. Served only on a connection that stays open; refused for an empty `project_directories`, or one that is relative or names no folder on this machine. Answers every project the connection is subscribed to, by its directory as the connection spelled it.";
    const SINCE_CONTRACT_VERSION: u32 = 2;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `read_project_changes`: read a project's change feed as it stands.
pub struct ReadProjectChanges;

impl ControlOperation for ReadProjectChanges {
    type Request = ReadProjectChangesRequest;
    type Result = ProjectTransactionsResourceContents;
    const METHOD_NAME: &'static str = "read_project_changes";
    const ONE_LINE_DOC: &'static str = "Read a project's change feed as it stands: its newest transactions, refused actions and media facts reads.";
    const AGENT_USAGE_NOTE: &'static str = "Read the change feed of the project in `project_directory`, opening it as `list_assets` does, as the resource `list_assets` names as `transactions_resource_uri` renders it: the project's UUID as `project`, its `project_directory`, and under `transactions` its newest 64 transactions, the actions refused and the assets whose media facts were read since the runtime started, newest first, each tagged by `status`. With `since_unix_ms`, a clock time in milliseconds since 1970, it is every transaction since the second it falls in, past the newest 64, beside the refused actions and media facts reads since that the runtime still keeps, the latest 100 of each, as to mark the edits of the past hour that `read_past_hour` reads. `subscribe_project_changes` sends a `project_changed` notification for each change after it, and `missed` when changes went unsent, after which the feed is read again and the project's files listed again. Refused for a folder with no `tatolab-project.json`.";
    const SINCE_CONTRACT_VERSION: u32 = 2;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `subscribe_graph_changes`: the connection is sent each change in some open projects'
/// live graphs.
pub struct SubscribeGraphChanges;

impl ControlOperation for SubscribeGraphChanges {
    type Request = SubscribeGraphChangesRequest;
    type Result = SubscribeGraphChangesResult;
    const METHOD_NAME: &'static str = "subscribe_graph_changes";
    const NEEDS_A_CONNECTION_THAT_STAYS_OPEN: bool = true;
    const ONE_LINE_DOC: &'static str = "Send this connection a `graph_changed` notification for each change in the named open projects' live graphs; a client that reads a graph once this answers misses none.";
    const AGENT_USAGE_NOTE: &'static str = "Subscribe the connection to the live graphs of `projects`, by project id, each open: from then on, each edit of one's graph is sent as a `graph_changed` notification with `change` `edited`, each change of a node's state with `node_state_changed`, its `node` by graph `id` and its `node_state`, and each start of the project, refusal of its start, or end of it with `started_or_ended`, until the connection closes. A connection that falls behind, and a project loaded again or unloaded, is sent `missed`, and the client reads the project's `graph` again; the subscription follows the project id across a reload. Served only on a connection that stays open; refused for an empty `projects` or a project not open. Answers every project the connection is subscribed to.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `subscribe_live_performance`: the connection is sent what some open projects do in each second.
pub struct SubscribeLivePerformance;

impl ControlOperation for SubscribeLivePerformance {
    type Request = SubscribeLivePerformanceRequest;
    type Result = SubscribeLivePerformanceResult;
    const METHOD_NAME: &'static str = "subscribe_live_performance";
    const NEEDS_A_CONNECTION_THAT_STAYS_OPEN: bool = true;
    const ONE_LINE_DOC: &'static str = "Send this connection what the named open projects do in each second, the last minute at once and then as each second ends.";
    const AGENT_USAGE_NOTE: &'static str = "Subscribe the connection to the live performance of `projects`, by project id, each open: a `live_performance_measured` notification with the seconds of the last minute follows at once, on every call, then one with each second as it ends, until the connection closes. The runtime measures once a second while the project runs, however many connections are subscribed. A second gives the counts of each wire in columns, in the order of the list of wires its `wire_list` names, which is sent in `wire_lists` once, before the first second that names it: `sent`, `read`, `passed_over` for a newer one, and `dropped`. Each is a total, so a rate is the difference of two seconds' totals over the difference of their `measured_at_us`, and a second never sent loses nothing; where a wire's `made` changed or a total went down, the two are not subtracted. Beside them is how old the content read was as it was read, absent while the project's time is held or it runs on any clock but real time. A wire carried in or out of a comp is given once, between the nodes it runs between, with the type of what it `carries` where that is settled, and one no message is sent on, as its value is worked out again at each read, is listed apart with no counts. A second gives what each node did in the last whole second in columns too, in the order of the list of nodes its `node_list` names, sent in `node_lists` the same way: the `runs` that finished, their `median_ms`, `ninety_ninth_percentile_ms` and `longest_ms`, the `processor_ms` its thread spent on them, the `ticks_skipped` of the project's beat between them, and the `graphics_ms` the graphics card took over its work that completed. These are the second's own, not totals, so those of a second not sent are lost. A node with no runs of its own, as a camera, has null for each but the last, and its `runs` in the list says why. What each step a node times, with `timed_block` or `report_timing`, came to in that same second is in `steps_and_values`, in the order of the `steps` of the list its `step_and_value_list` names, sent in `step_and_value_lists` the same way: how many `times` it finished, their `median_ms` and `longest_ms`, and their `total_ms`, of which `own_ms` was not spent in other steps inside them, though a time given with `report_timing` is not taken off the step it was spent in; `last_value` is the last value reported under each of the list's `values`. A function node worked out inside another node's runs has its steps and values under that node. `ticks_skipped_for_the_graphics_card` is how many ticks the whole project skipped as the graphics card was behind. `starts_over` says to let go of all that was sent before: on the first notification after each call, and after a reload, which the subscription follows. Served only on a connection that stays open; refused for an empty `projects` or a project not open. Answers every project the connection is subscribed to.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `subscribe_finished_pictures`: the connection is sent when a node of an open project finished
/// each picture.
pub struct SubscribeFinishedPictures;

impl ControlOperation for SubscribeFinishedPictures {
    type Request = SubscribeFinishedPicturesRequest;
    type Result = SubscribeFinishedPicturesResult;
    const METHOD_NAME: &'static str = "subscribe_finished_pictures";
    const NEEDS_A_CONNECTION_THAT_STAYS_OPEN: bool = true;
    const ONE_LINE_DOC: &'static str = "Send this connection when a node of an open project finished each picture, those of the last minute at once and then as they come.";
    const AGENT_USAGE_NOTE: &'static str = "Subscribe the connection to the pictures the node `node`, by its graph `id`, of the open project `project_id` finishes, to draw the time between them. A `pictures_finished` notification with those of the last minute follows at once, on every call, then up to four a second with those finished since, until the connection closes. A picture is what the node did on one tick, and is finished once the last of its graphics work on it is done on the graphics card, not as it is sent on; a run with no graphics work is one too, finished as it ends. `tick_ms` is how long one tick of the project's clock is, absent for a clock that steps as fast as it can or faster than real time. `untimed` counts pictures the graphics card told no times of. A project whose time is held runs its nodes on, so its pictures keep coming, with `while_held` true. `read_project_tick` tells what every node did in a picture's tick. A connection is sent the pictures of one node of each project: another call for the project replaces the node. `starts_over` says to let go of all that was sent before: on the first notification after each call, and after the project started again or the node was renamed, which the subscription follows. Served only on a connection that stays open; refused for a project not open. A node that has no runs of its own, as a camera, or is not in the project, finishes no pictures.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `read_past_hour`: read what nodes and wires of an open project did over the past hour.
pub struct ReadPastHour;

impl ControlOperation for ReadPastHour {
    type Request = ReadPastHourRequest;
    type Result = ReadPastHourToolResult;
    const METHOD_NAME: &'static str = "read_past_hour";
    const ONE_LINE_DOC: &'static str = "Read what nodes and wires of an open project did over the past hour, a point every ten seconds.";
    const AGENT_USAGE_NOTE: &'static str = "Read what the open project `project_id` did over the past hour, whether or not anyone was watching: the runtime keeps a point every ten seconds from when the project opens, and lets each go after an hour. `points` gives when each ended, on the machine's monotonic clock and in clock time, and how many of its seconds were measured; a stretch the project was stopped in has none, so a line is not to be drawn across it. `tick_ms` is how long one tick of the project's clock is now, as `subscribe_finished_pictures` tells it. Each node of `nodes`, by its graph `id`, is answered with its runs, their median, 99th percentile and longest, its processor and graphics time a second, the pictures it finished with the gaps between them, and the last of each value it reported; each wire of `wires`, by the link id `graph` gives, with its messages sent, read, passed over and dropped and how old its content was. Every percentile is of its own ten seconds: an hour's cannot be worked out from them. A node keeps its past when it is renamed, built again or its process restarts, and a wire when it is made again between the same ports. One the past hour tells nothing of is left out. `read_project_changes` with `since_unix_ms` reads the edits made in the hour. Refused for a project not open.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `read_project_tick`: read what every node of an open project did in one recent tick.
pub struct ReadProjectTick;

impl ControlOperation for ReadProjectTick {
    type Request = ReadProjectTickRequest;
    type Result = ReadProjectTickToolResult;
    const METHOD_NAME: &'static str = "read_project_tick";
    const ONE_LINE_DOC: &'static str =
        "Read what every node of an open project did in one tick of the last minute.";
    const AGENT_USAGE_NOTE: &'static str = "Read what every node of the open project `project_id` did in one tick of its clock, whether or not it is recorded: `tick` and `beat_epoch` are those `pictures_finished` gives of a picture. Each node that ran on the tick is answered by when it began, with how long its runs on it took, the processor time its thread spent in them and how long the graphics card took over its work. A node that runs on an interval of its own, or on none, is on no tick of the project's and is left out. The runtime keeps the last minute, so an older tick has no nodes. Refused for a project not open.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `read_node_contents`: read what one node of an open project holds inside it.
pub struct ReadNodeContents;

impl ControlOperation for ReadNodeContents {
    type Request = ReadNodeContentsRequest;
    type Result = ReadNodeContentsToolResult;
    const METHOD_NAME: &'static str = "read_node_contents";
    const ONE_LINE_DOC: &'static str =
        "Read what a node of an open project holds inside it, such as a scene's prims.";
    const AGENT_USAGE_NOTE: &'static str = "Read what the node `node`, by its graph `id`, of the open project `project_id` holds inside it, such as a scene's prims: the rows `graph` lists as its `components.contents`, parents before their children, with the `revision` they are of. `graph` read with `without_contents` gives each node's `revision` in its `components.contents_held`, so a client reads the rows again only once that is another than the one it read. A node that reports none answers no rows and a null `revision`. Refused for a project not open or a node it does not hold.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `subscribe_input_value_changes`: the connection is sent each change of the value an input of
/// some open projects reads.
pub struct SubscribeInputValueChanges;

impl ControlOperation for SubscribeInputValueChanges {
    type Request = SubscribeInputValueChangesRequest;
    type Result = SubscribeInputValueChangesResult;
    const METHOD_NAME: &'static str = "subscribe_input_value_changes";
    const NEEDS_A_CONNECTION_THAT_STAYS_OPEN: bool = true;
    const ONE_LINE_DOC: &'static str = "Send this connection an `input_value_changed` notification for each change of the value an input of the named open projects reads.";
    const AGENT_USAGE_NOTE: &'static str = "Subscribe the connection to the input values of `projects`, by project id, each open: from then on, each change of the value an input reads while unlinked, set live or saved, is sent as an `input_value_changed` notification naming its `node` and `input`, with the `value` and `value_comes_from` `graph` renders for that input, until the connection closes; the caller of a set is sent it too. A bundle input's change is sent for each member it changes, naming the `member`, with the `value` and `value_comes_from` of that member's row of `member_values`. Changes are sent at most once each 33 ms for one input, or one member of a bundle input, the newest kept, and the last value is always sent. A connection that follows a comp's graph and has not subscribed here is sent `graph_changed` `edited` for a value change instead, at most once each 500 ms for each project; one that subscribed is sent no `edited` for a value set live, and `graph_changed` `missed` when it may have missed changes, so it reads `graph` again. Served only on a connection that stays open; refused for an empty `projects` or a project not open. Answers every project the connection is subscribed to.";
    const SINCE_CONTRACT_VERSION: u32 = 3;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `subscribe_project_action_changes`: the connection is sent each change of a project action.
pub struct SubscribeProjectActionChanges;

impl ControlOperation for SubscribeProjectActionChanges {
    type Request = SubscribeProjectActionChangesRequest;
    type Result = SubscribeProjectActionChangesResult;
    const METHOD_NAME: &'static str = "subscribe_project_action_changes";
    const NEEDS_A_CONNECTION_THAT_STAYS_OPEN: bool = true;
    const ONE_LINE_DOC: &'static str = "Send this connection a `project_action_changed` notification each time a project action changes.";
    const AGENT_USAGE_NOTE: &'static str = "Subscribe the connection to every project action: from then on, each time one is queued, moves on or ends, its id is sent as a `project_action_changed` notification with `change` `changed`, and `describe_project_action` describes it, until the connection closes. A connection that falls behind is sent `missed`, and the client describes each action it follows again. Served only on a connection that stays open. Answers `actions_under_way`, the id of each action queued or running as the subscription began.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Running;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE_BUT_THE_AGENT_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
}

/// `describe_runtime`: this runtime's version, build, uptime, machine and Tato Studio Camera's
/// state.
pub struct DescribeRuntime;

impl ControlOperation for DescribeRuntime {
    type Request = DescribeRuntimeRequest;
    type Result = DescribeRuntimeToolResult;
    const METHOD_NAME: &'static str = "describe_runtime";
    const ONE_LINE_DOC: &'static str = "Describe this runtime: its version, its build id, how long it has been up, where it logs, its machine's name and Tato Studio Camera's state.";
    const AGENT_USAGE_NOTE: &'static str = "Describe this runtime: its crate `version`, its `build_id` (`<version>+<git sha>.<per-build nonce>`, telling two builds of one version apart), `up_for_ms`, the monotonic milliseconds since its engine started — a restart resets it — `runtime_log_directory`, the folder its own log is written to, `null` when it keeps none, and `machine`, the machine's name, the first part of `<machine>/<project id>/<node>/<port>`, which `graph` gives every open project's graph under, and `tato_studio_camera`, the macOS virtual camera's `state`: `running` when a `VirtualCameraSink` can feed it, `waiting_for_approval` until the person allows it in System Settings, `waiting_for_restart` until the Mac restarts, `not_running` when macOS says it is on but did not start it, which the person mends by turning it off and on in System Settings, `turning_on`, `refused` with `because`, or `not_carried` on Linux and outside Tato Studio. Names no project.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::DESCRIBE_RUNTIME);
}

/// `list_audio_capture_devices`: the machine's audio inputs and output monitors, by the id a
/// microphone's `device_id` takes.
pub struct ListAudioCaptureDevices;

impl ControlOperation for ListAudioCaptureDevices {
    type Request = ListAudioCaptureDevicesRequest;
    type Result = ListAudioCaptureDevicesToolResult;
    const METHOD_NAME: &'static str = "list_audio_capture_devices";
    const ONE_LINE_DOC: &'static str = "List the machine's audio inputs and the monitors of its outputs, each by the id a Microphone Source's `device_id` takes, its name and its kind.";
    const AGENT_USAGE_NOTE: &'static str = "List each audio capture device this machine's audio backend can open, which a Microphone Source's `device_id` names: its `id`, the `name` a person reads and its `kind`, `input` or `output_monitor` (what an output plays). Inputs come first, the default input first, then the outputs' monitors, the default output's first; leaving `device_id` unset takes the default input. Where the backend has a default output's monitor — on PipeWire, each sink has one, `<sink>.monitor` — the list holds `@DEFAULT_MONITOR@` ahead of the monitors: a `device_id` of `@DEFAULT_MONITOR@` captures what the default output plays, whichever it is when the node opens, so a saved project names no machine's own output; on a backend with none it is refused when the node opens. `audio_backend` names the backend: `pipewire`, `alsa`, `coreaudio`, or `silent-null` where the runtime found none, which lists nothing and captures silence. A `kind` this client does not know reads as `other`. Names no project.";
    const SINCE_CONTRACT_VERSION: u32 = 3;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> =
        Some(worked_examples::LIST_AUDIO_CAPTURE_DEVICES);
}

/// `list_video_capture_devices`: the machine's cameras, by the id a Camera Source's `device_id`
/// takes.
pub struct ListVideoCaptureDevices;

impl ControlOperation for ListVideoCaptureDevices {
    type Request = ListVideoCaptureDevicesRequest;
    type Result = ListVideoCaptureDevicesToolResult;
    const METHOD_NAME: &'static str = "list_video_capture_devices";
    const ONE_LINE_DOC: &'static str = "List the machine's cameras, each by the id a Camera Source's `device_id` takes and its name.";
    const AGENT_USAGE_NOTE: &'static str = "List each camera this machine's video backend can open, which a Camera Source's `device_id` names: its `id` (a `/dev/videoN` path on V4L2, an AVFoundation unique id on macOS) and the `name` a person reads. They come in the order an unset `device_id` picks from: leaving it unset opens the first. `video_backend` names the backend: `v4l2`, `avfoundation`, or `refusing-null` where the runtime found none, which lists nothing. Names no project.";
    const SINCE_CONTRACT_VERSION: u32 = 5;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> =
        Some(worked_examples::LIST_VIDEO_CAPTURE_DEVICES);
}

/// `list_open_projects`: every project the runtime holds, with its state.
pub struct ListOpenProjects;

impl ControlOperation for ListOpenProjects {
    type Request = ListOpenProjectsRequest;
    type Result = ListOpenProjectsToolResult;
    const METHOD_NAME: &'static str = "list_open_projects";
    const ONE_LINE_DOC: &'static str =
        "List every project the runtime holds, by project id, with its location and state.";
    const AGENT_USAGE_NOTE: &'static str = "List every project the runtime holds, open or recorded: its running id as `project_id`, its `display_name`, the name its `tatolab-project.json` gives it, its `location` — its project directory and its project's UUID as `project` — and its state: `running` (open and running, or recorded open and run again at the runtime's next start), `closed` (its project closed by `close_project`, not loaded, until `open_project`), `preparing` (an action that loads it — an `open_project` or `reload_project` — is queued or under way on it, named by `action`, on its `step`: `reading_the_graph_documents`, `making_the_venv` or `starting`, `null` while it waits), `closing` (a `close_project`, `remove_project` or `delete_project` of its project is queued or under way on it, named by `action`, on the step `unloading`, `null` while it waits), or `failed` (its code, its venv or its load failed, and held from its document when that reads, its graph there to read and edit and nothing running, until a `reload_project` retries it; its start was refused, and held loaded with its graph to read and edit while the runtime starts it again by itself, after doubling waits and on each edit, at its next start too, until a start lands or a `close_project` ends the tries; implicated in the runtime's last two crashes in a row, and held at a start from its document with none of its node code read until a `reload_project` of its project tries it; or recorded by an earlier runtime, never loaded, with `failed_because` saying to run it again and `remove_project` forgetting it), with the node count of its loaded graph (`null` when it is not loaded), `failed_because`, why a failed project failed (`null` otherwise), and `capture_devices_whose_access_was_never_asked_for`, each of `camera` and `microphone` that a node of the loaded project refused because nobody has asked the user for its access, as when the runtime re-loaded the project on its own at its start (empty otherwise): a `close_project` then `open_project` of its project asks. Its `condition` answers its load and health apart, whatever `state` says: `load` (`not_loaded`, `loading`, `loaded` — its graph held to read and edit, running unless it failed — or `unloading`), `health` (`healthy`, `degraded` while a node of it fails, raises or is not ready, or `failed` until a recovery is made), and `diagnostics`, each problem behind its health: its `kind`, its `place` (`{\"on\": \"project\"}`, a comp by `comp`, a node by `node_id`, `node_name` and the `comp` it runs in, or a link by `from_node`, `from_port`, `to_node` and `to_port`), the runtime's `words` and the `recovery` that applies: `retry_the_load` (a `reload_project` of its project), `fix_the_code`, `fix_the_dependencies`, `fix_the_link`, `remove_the_project` (a `remove_project` of the project directory its record names), `wait_for_the_node`, `change_an_input_the_build_read` (set or wire a new value on an input a failed build of a node's computed value read), `change_an_input` (set or wire a new value on an input of the failed node, change a link of it or fix its code, and the runtime makes that node anew in place while the rest of the project runs), `wait_while_the_runtime_retries` (nothing: the runtime tries again by itself, waiting twice as long after each failure, making the failed node anew in place or building again the computed value of it a device refused), `close_and_open_the_project` (a `close_project` then `open_project` of its project, which asks for a capture device's access), `restart_the_runtime` (stop the runtime and start it again, as a lost GPU asks: the next start loads each open project again) or `wait_for_the_start` (nothing: the runtime starts the project again by itself, and an edit that removes what the words name starts it at once). A kind or value this client does not know reads as the set's fallback: `other` for a kind, `not_loaded`, `failed` and `retry_the_load` for the rest.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Running;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ListedAsATool;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::LIST_PROJECTS);
}

/// `graph`: a comp's graph, an open project's, or every open project's.
pub struct Graph;

impl ControlOperation for Graph {
    type Request = GraphRequest;
    type Result = GraphToolResult;
    const METHOD_NAME: &'static str = "graph";
    const ONE_LINE_DOC: &'static str = "Export a comp's graph, an open project's, or every open project's, with each node's and link's state.";
    const AGENT_USAGE_NOTE: &'static str = "Export a graph as JSON: given a comp's asset UUID as `comp`, that comp's own level; given a project id, the open project's root, each comp it places as a node of `kind` `fragment` holding the comp's own nodes and links; with the project it runs in as `project_id`, its nodes by name with their types, the values their graph document holds for their inputs (`input_values`) and their ports, each input with the `value` it reads while unlinked and `value_comes_from`, where that value comes from: `live`, `saved` or `default`, or `wire` with no `value` when a link feeds it, and `takes_a_wire`, whether a link may end at it as `connect` rules: false for an input of a type no message carries, a pin group's count, and every input its node is handed on a `GraphInput`, `GraphOutput`, `SetVariable` or `GetVariable`; a port whose pin type is exact names it as `pin_type`, with its `flow`, and a port whose pin states annotations, such as its `range` and the `control` that sets it, carries them as `annotations`, a top-level Graph Input's `value` input those its other inputs state. Its links by node and port, each link between two typed pins with `free_conversion` `true` where the input reads the output as its own type at no cost and the `warnings` that judgment gave, with each node's and link's live state and counters beside them, and this machine's name (`machine`), the first part of `<machine>/<project id>/<node>/<port>`. A fragment — a graph generator's stored output — renders as one node of `kind` `fragment` whose ports are its Graph Input and Output nodes' and whose `fragment` holds its own nodes and links, a fragment inside it rendered the same way; its nodes run under their path of names, `look/soft/blur`. A node that keeps a state carries its `health` in its `components` (`healthy`, `not_ready`, `raising` or `failed`) with the `diagnostics` behind it, left out while it has none; a fragment's own node carries neither. Each project's graph carries its `condition`, as `list_open_projects` answers it. A node that holds things inside it, such as a scene's prims, lists them as `contents` in its `components`, with `contents_held`, how many `rows` they are and the `revision` they are of; pass `without_contents` `true` to leave `contents` out, tens of thousands of rows in a big scene, and read one node's with `read_node_contents`. Without `comp`, `{machine, projects}` holds every open project's graph.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ListedAsATool;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::GRAPH);
}

/// `logs`: read a project's log records after a cursor, oldest first.
pub struct Logs;

impl ControlOperation for Logs {
    type Request = LogsRequest;
    type Result = LogsToolResult;
    const METHOD_NAME: &'static str = "logs";
    const ONE_LINE_DOC: &'static str = "Read a project's log records after a cursor, oldest first.";
    const AGENT_USAGE_NOTE: &'static str = "Read a project's log records after the cursor `after`, oldest first, each as the project's JSONL log on disk holds it: every comp of the project and every load of it writes that one log, each record stamped with its `project_id` — none for a load's own lines, uv's among them — across the runtime's runs, whether the project is still recorded or not. `project_id` narrows to the records the open project wrote, and `action` to the records of one project action — every record its load wrote, uv's among them, and the records of the project it started. Pass the result's `next_after` back as `after` to read on; `records_no_longer_held` is true when retention deleted the segment `after` named, so the page resumes at the oldest record held. A project that has logged nothing answers no records.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Observe;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ListedAsATool;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::LOGS);
}
