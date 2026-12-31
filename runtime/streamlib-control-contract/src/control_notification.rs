// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The notifications a runtime sends a subscribed connection, each declared once as the
//! operations are.

use schemars::{JsonSchema, SchemaGenerator};
use serde::{Deserialize, Serialize};
pub use streamlib_runtime_client_contract::local_api_wire_contract::NodeStateOnTheWire;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    InputValueComesFromOnTheWire, LivePerformanceMeasuredOnTheWire, NodeTypeOfOneProjectSource,
    PicturesFinishedOnTheWire, ProjectTransactionOnTheWire,
};
use uuid::Uuid;

use crate::control_operation::{ControlOperationExposure, ControlOperationStability};

/// One notification the runtime sends: its method, its params, and what the contract file says
/// about it.
pub trait ControlNotification {
    /// The params it carries.
    type Params: Serialize + JsonSchema;

    /// The method name it is sent under.
    const METHOD_NAME: &'static str;
    /// One sentence saying what it tells of.
    const ONE_LINE_DOC: &'static str;
    /// The operation whose call starts it being sent.
    const SUBSCRIBED_BY_METHOD_NAME: &'static str;
    /// The contract version it first appeared in.
    const SINCE_CONTRACT_VERSION: u32;
    /// Whether it may still change without a contract version bump.
    const STABILITY: ControlOperationStability;
    /// Which surfaces send it.
    const EXPOSURES: &'static [ControlOperationExposure];
}

/// One row of the notification table.
#[derive(Clone, Copy)]
pub struct ControlNotificationDeclaration {
    /// The method name.
    pub method_name: &'static str,
    /// The one-line doc.
    pub one_line_doc: &'static str,
    /// The operation that subscribes to it.
    pub subscribed_by_method_name: &'static str,
    /// The contract version it first appeared in.
    pub since_contract_version: u32,
    /// Its stability.
    pub stability: ControlOperationStability,
    /// The surfaces sending it.
    pub exposures: &'static [ControlOperationExposure],
    /// The schema of its params, its named types added to the generator's definitions.
    pub params_json_schema: fn(&mut SchemaGenerator) -> schemars::Schema,
}

impl ControlNotificationDeclaration {
    /// The table row of `Notification`.
    pub const fn of<Notification: ControlNotification>() -> Self {
        Self {
            method_name: Notification::METHOD_NAME,
            one_line_doc: Notification::ONE_LINE_DOC,
            subscribed_by_method_name: Notification::SUBSCRIBED_BY_METHOD_NAME,
            since_contract_version: Notification::SINCE_CONTRACT_VERSION,
            stability: Notification::STABILITY,
            exposures: Notification::EXPOSURES,
            params_json_schema: the_json_schema_of::<Notification::Params>,
        }
    }
}

fn the_json_schema_of<Described: JsonSchema>(
    schema_generator: &mut SchemaGenerator,
) -> schemars::Schema {
    schema_generator.subschema_for::<Described>()
}

/// What changed on a project's change feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectChangeKindOnTheWire {
    /// A transaction applied and its history records it.
    Applied,
    /// The runtime refused an action on the project, which no history records.
    Refused,
    /// The runtime finished reading an asset's media facts.
    MediaFactsRead,
    /// The runtime made the project's venv current with what it holds, as after an import is
    /// added, updated or removed.
    VenvMadeCurrent,
    /// The project offers node types its last listing did not; `node_types` names them.
    NodeTypesAdded,
    /// The project no longer offers node types its last listing did; `node_types` names them as
    /// that listing read them.
    NodeTypesRemoved,
    /// Node types the project still offers by the same `type` changed their declaration or
    /// source; `node_types` names them as they read now.
    NodeTypesUpdated,
    /// Files in the project's folder changed, appeared or went away, an editor's saves and a
    /// transaction's own writes alike; `files` names them.
    FilesChanged,
    /// The connection fell behind and missed changes, or files changed in the project's folder
    /// that the OS did not name; the client reads the change feed and lists the project again.
    Missed,
}

/// `project_changed`'s params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectChangedNotificationParams {
    /// The project, by UUID.
    pub project: Uuid,
    /// What changed; `missed` when the connection fell behind, and the client reads the project's
    /// change feed again.
    pub change: ProjectChangeKindOnTheWire,
    /// The transaction that applied, when `change` is `applied`; its `undo_state` is absent.
    pub transaction: Option<ProjectTransactionOnTheWire>,
    /// The files that changed, by path relative to the project with `/` between segments, when
    /// `change` is `files_changed`; a hidden folder, `node_modules`, `__pycache__` and a Python
    /// virtual environment are never named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    /// The node types that changed, each beside the source its code comes from, when `change` is
    /// `node_types_added`, `node_types_removed` or `node_types_updated`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_types: Option<Vec<NodeTypeOfOneProjectSource>>,
}

/// `project_changed`: one change on a subscribed project's feed.
pub struct ProjectChanged;

impl ControlNotification for ProjectChanged {
    type Params = ProjectChangedNotificationParams;
    const METHOD_NAME: &'static str = "project_changed";
    const ONE_LINE_DOC: &'static str = "A change on the feed of a project the connection subscribed to: a transaction applied, an action refused, media facts read, its venv made current, node types it offers added, removed or updated, or files in its folder changed.";
    const SUBSCRIBED_BY_METHOD_NAME: &'static str = "subscribe_project_changes";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const EXPOSURES: &'static [ControlOperationExposure] = &[
        ControlOperationExposure::Studio,
        ControlOperationExposure::Public,
    ];
}

/// What changed in a comp of an open project's live graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphChangeKindOnTheWire {
    /// A node or a link was added, removed or changed; or an input's value changed, told
    /// at most once each 500 ms for each project to a connection not subscribed to the project's
    /// input value changes.
    Edited,
    /// One node's state changed, named by `node` and `node_state`.
    NodeStateChanged,
    /// The project started, its start was refused, or it ended.
    StartedOrEnded,
    /// The raise a node's `process()` keeps, why it is not ready, its health, what it holds, the
    /// work it does in the background, what its outputs carry, or a link's state changed, or it
    /// timed a step of a new name; sent at most once every 500 ms per project, and the client
    /// reads the graph again. Drops and refused messages are not told by it: a wire's drops are in
    /// `live_performance_measured`, and an output's refused messages in `graph`.
    DropsRaisesOrLinkStatesChanged,
    /// The connection missed changes, or the project was loaded again or unloaded, and the client
    /// reads the graph again.
    Missed,
}

/// `graph_changed`'s params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GraphChangedNotificationParams {
    /// The open project, by project id.
    pub project_id: String,
    /// What changed; `missed` when the client reads the graph again.
    pub change: GraphChangeKindOnTheWire,
    /// The node whose state changed, by its graph `id`, when `change` is `node_state_changed`.
    pub node: Option<String>,
    /// The node's new state, when `change` is `node_state_changed`.
    pub node_state: Option<NodeStateOnTheWire>,
}

/// `graph_changed`: one change in the live graph of an open project the connection subscribed to.
pub struct GraphChanged;

impl ControlNotification for GraphChanged {
    type Params = GraphChangedNotificationParams;
    const METHOD_NAME: &'static str = "graph_changed";
    const ONE_LINE_DOC: &'static str = "A change in the live graph of an open project the connection subscribed to: an edit, a node's new state, a start or end of the project, new raises, contents or link states, or `missed`.";
    const SUBSCRIBED_BY_METHOD_NAME: &'static str = "subscribe_graph_changes";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const EXPOSURES: &'static [ControlOperationExposure] = &[
        ControlOperationExposure::Studio,
        ControlOperationExposure::Public,
    ];
}

/// `input_value_changed`'s params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InputValueChangedNotificationParams {
    /// The open project, by project id.
    pub project_id: String,
    /// The node, by its graph `id`.
    pub node: String,
    /// The input, by name.
    pub input: String,
    /// The member of a bundle input whose value changed, by name, as each row of `graph`'s
    /// `member_values` names it; named for every change of a bundle input, absent for any other
    /// input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    /// The value the input, or its member `member`, reads now, as `graph` renders it: null when
    /// a link feeds it or it reads nothing.
    pub value: Option<serde_json::Value>,
    /// Where `value` comes from; `wire` when a link feeds the input or the member, absent when
    /// it reads nothing.
    pub value_comes_from: Option<InputValueComesFromOnTheWire>,
}

/// `input_value_changed`: the value an input of an open project the connection subscribed to reads
/// changed.
pub struct InputValueChanged;

impl ControlNotification for InputValueChanged {
    type Params = InputValueChangedNotificationParams;
    const METHOD_NAME: &'static str = "input_value_changed";
    const ONE_LINE_DOC: &'static str = "The value an input of an open project the connection subscribed to reads changed, set live or saved, with the `value` and `value_comes_from` `graph` renders for it; sent at most once each 33 ms for one input, ending on the last value.";
    const SUBSCRIBED_BY_METHOD_NAME: &'static str = "subscribe_input_value_changes";
    const SINCE_CONTRACT_VERSION: u32 = 3;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const EXPOSURES: &'static [ControlOperationExposure] = &[
        ControlOperationExposure::Studio,
        ControlOperationExposure::Public,
    ];
}

/// `live_performance_measured`: what an open project the connection subscribed to did in each
/// second it was not sent yet.
pub struct LivePerformanceMeasured;

impl ControlNotification for LivePerformanceMeasured {
    type Params = LivePerformanceMeasuredOnTheWire;
    const METHOD_NAME: &'static str = "live_performance_measured";
    const ONE_LINE_DOC: &'static str = "What an open project the connection subscribed to did in each second not sent before: the last minute at once, then one second as each ends.";
    const SUBSCRIBED_BY_METHOD_NAME: &'static str = "subscribe_live_performance";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const EXPOSURES: &'static [ControlOperationExposure] = &[
        ControlOperationExposure::Studio,
        ControlOperationExposure::Public,
    ];
}

/// `pictures_finished`: when a node of an open project the connection subscribed to finished each
/// picture it was not sent yet.
pub struct PicturesFinished;

impl ControlNotification for PicturesFinished {
    type Params = PicturesFinishedOnTheWire;
    const METHOD_NAME: &'static str = "pictures_finished";
    const ONE_LINE_DOC: &'static str = "When a node of an open project the connection subscribed to finished each picture not sent before: those of the last minute at once, then up to four times a second.";
    const SUBSCRIBED_BY_METHOD_NAME: &'static str = "subscribe_finished_pictures";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const EXPOSURES: &'static [ControlOperationExposure] = &[
        ControlOperationExposure::Studio,
        ControlOperationExposure::Public,
    ];
}

/// What happened to the project actions a connection follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectActionChangeKindOnTheWire {
    /// The action named by `action` changed.
    Changed,
    /// The connection missed changes, and the client describes each action it follows again.
    Missed,
}

/// `project_action_changed`'s params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectActionChangedNotificationParams {
    /// What happened; `missed` when the client calls `describe_project_action` for each action it
    /// follows.
    pub change: ProjectActionChangeKindOnTheWire,
    /// The action that changed, by id, when `change` is `changed`.
    pub action: Option<String>,
}

/// `project_action_changed`: one project action changed.
pub struct ProjectActionChanged;

impl ControlNotification for ProjectActionChanged {
    type Params = ProjectActionChangedNotificationParams;
    const METHOD_NAME: &'static str = "project_action_changed";
    const ONE_LINE_DOC: &'static str =
        "A project action changed, which `describe_project_action` describes, or `missed`.";
    const SUBSCRIBED_BY_METHOD_NAME: &'static str = "subscribe_project_action_changes";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const EXPOSURES: &'static [ControlOperationExposure] = &[
        ControlOperationExposure::Studio,
        ControlOperationExposure::Public,
    ];
}

/// What happened to the runtime's performance recordings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordingChangeKindOnTheWire {
    /// The recording named by `recording_id` began, ended, changed or is gone, or the limits
    /// changed when it names none.
    Changed,
    /// The connection missed changes.
    Missed,
}

/// `recordings_changed`'s params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RecordingsChangedNotificationParams {
    /// What happened; on either the client calls `list_recordings` again.
    pub change: RecordingChangeKindOnTheWire,
    /// The recording that changed, by id, when `change` is `changed` and it is not the limits.
    pub recording_id: Option<String>,
}

/// `recordings_changed`: a performance recording, or the limits they are held to, changed.
pub struct RecordingsChanged;

impl ControlNotification for RecordingsChanged {
    type Params = RecordingsChangedNotificationParams;
    const METHOD_NAME: &'static str = "recordings_changed";
    const ONE_LINE_DOC: &'static str = "A performance recording began, ended, changed or was deleted, or the limits they are held to changed, which `list_recordings` lists, or `missed`.";
    const SUBSCRIBED_BY_METHOD_NAME: &'static str = "subscribe_recording_changes";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const EXPOSURES: &'static [ControlOperationExposure] = &[
        ControlOperationExposure::Studio,
        ControlOperationExposure::Public,
    ];
}

/// The most records one `project_log_records_written` carries; a longer run of writes is sent
/// as several, one after another.
pub const PROJECT_LOG_RECORDS_PER_NOTIFICATION: usize = 500;

/// `project_log_records_written`'s params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectLogRecordsWrittenNotificationParams {
    /// The project, by its directory as the connection spelled it to
    /// `subscribe_project_log_records`; once for each spelling of one project subscribed.
    pub project_directory: std::path::PathBuf,
    /// The records written after `after`, oldest first, each as the project's JSONL log holds it.
    pub records: Vec<serde_json::Value>,
    /// The cursor these records follow: the previous notification's `next_after`, or the log's
    /// end when the connection subscribed. A client whose own cursor is another reads `logs` from
    /// its cursor `until` `next_after` instead of appending these.
    pub after: String,
    /// The cursor just past these records, which the next notification for the project follows.
    pub next_after: String,
    /// Whether retention deleted records between `after` and these.
    pub records_no_longer_held: bool,
}

/// `project_log_records_written`: the new records of a subscribed project's log.
pub struct ProjectLogRecordsWritten;

impl ControlNotification for ProjectLogRecordsWritten {
    type Params = ProjectLogRecordsWrittenNotificationParams;
    const METHOD_NAME: &'static str = "project_log_records_written";
    const ONE_LINE_DOC: &'static str = "The new records of a project's log the connection subscribed to, with the cursors they follow and end at.";
    const SUBSCRIBED_BY_METHOD_NAME: &'static str = "subscribe_project_log_records";
    const SINCE_CONTRACT_VERSION: u32 = 2;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const EXPOSURES: &'static [ControlOperationExposure] = &[
        ControlOperationExposure::Studio,
        ControlOperationExposure::Public,
    ];
}

/// Every notification the contract declares.
pub const CONTROL_NOTIFICATIONS: &[ControlNotificationDeclaration] = &[
    ControlNotificationDeclaration::of::<ProjectChanged>(),
    ControlNotificationDeclaration::of::<GraphChanged>(),
    ControlNotificationDeclaration::of::<InputValueChanged>(),
    ControlNotificationDeclaration::of::<LivePerformanceMeasured>(),
    ControlNotificationDeclaration::of::<PicturesFinished>(),
    ControlNotificationDeclaration::of::<ProjectActionChanged>(),
    ControlNotificationDeclaration::of::<ProjectLogRecordsWritten>(),
    ControlNotificationDeclaration::of::<RecordingsChanged>(),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_operations::CONTROL_OPERATIONS;

    #[test]
    fn every_notification_is_subscribed_to_by_a_registered_operation() {
        for declaration in CONTROL_NOTIFICATIONS {
            assert!(
                CONTROL_OPERATIONS
                    .iter()
                    .any(|operation| operation.method_name == declaration.subscribed_by_method_name),
                "`{}` names `{}`, which the registry does not hold",
                declaration.method_name,
                declaration.subscribed_by_method_name
            );
        }
    }
}
