// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The operations on a pending change: every edit made for one request, held as one until a
//! person accepts it or undoes it.

use streamlib_runtime_client_contract::local_api_wire_contract::{
    DuplicateProjectToolResult, ListPendingChangesToolResult, ProjectTransactionOnTheWire,
};

use super::EVERY_SURFACE;
use super::worked_examples;
use crate::control_operation::{
    ControlOperation, ControlOperationAgentToolListing, ControlOperationEffect,
    ControlOperationExample, ControlOperationExposure, ControlOperationGroup,
    ControlOperationStability,
};
use crate::control_operation_requests::{
    AcceptOrUndoChangeRequest, DuplicateProjectBeforeChangeRequest,
    OneProjectByItsDirectoryRequest, PutBackChangeValuesRequest,
};

/// `list_pending_changes`: answer each change of a project that is neither accepted nor undone, as what its edits come to together.
pub struct ListPendingChanges;

impl ControlOperation for ListPendingChanges {
    type Request = OneProjectByItsDirectoryRequest;
    type Result = ListPendingChangesToolResult;
    const METHOD_NAME: &'static str = "list_pending_changes";
    const ONE_LINE_DOC: &'static str = "Answer each change of a project that is neither accepted nor undone, as what its edits come to together.";
    const AGENT_USAGE_NOTE: &'static str = "Answer each pending change of the project: every edit whose `author` named one `request`, held as one change until `accept_change` accepts it or `undo_change` undoes it. Each says the request's words, its transactions, the nodes and links it added or removed, each input value it changed with its value before, after and now, and everything else it did as history records it. What one of its edits did and a later one took back is left out. An undone edit is not part of it, and is again once redone.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Graph;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::LIST_PENDING_CHANGES);
}

/// `accept_change`: accept a pending change of a project: its edits stay, and it is pending no more.
pub struct AcceptChange;

impl ControlOperation for AcceptChange {
    type Request = AcceptOrUndoChangeRequest;
    type Result = ProjectTransactionOnTheWire;
    const METHOD_NAME: &'static str = "accept_change";
    const ONE_LINE_DOC: &'static str =
        "Accept a pending change of a project: its edits stay, and it is pending no more.";
    const AGENT_USAGE_NOTE: &'static str = "Accept the pending change `change`: nothing it did is touched, and `list_pending_changes` answers it no more. It is recorded on the project's history as a transaction with no operations, `accepts_change` naming the request. Each edit can still be undone by its own author's `undo`. An edit made for the same request afterwards is pending anew. An agent leaves this to the person who asked.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Graph;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::ACCEPT_CHANGE);
}

/// `undo_change`: undo every edit of a pending change of a project at once, as one new transaction.
pub struct UndoChange;

impl ControlOperation for UndoChange {
    type Request = AcceptOrUndoChangeRequest;
    type Result = ProjectTransactionOnTheWire;
    const METHOD_NAME: &'static str = "undo_change";
    const ONE_LINE_DOC: &'static str =
        "Undo every edit of a pending change of a project at once, as one new transaction.";
    const AGENT_USAGE_NOTE: &'static str = "Undo the whole pending change `change` at once, whoever made its edits, as one transaction by `author`: the inverse of each edit, the latest first, applied to the running comps and to the project, whole or not at all. That author's `undo` brings the whole change back. Refused when an edit of it no longer comes undone: a node it added was removed since, or a file it wrote was edited since. Answers the transaction applied, with `takes_back` naming each it undid.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Graph;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Destroys;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::UNDO_CHANGE);
}

/// `put_back_change_values`: put single input values of a pending change back to what they were before it, as one transaction.
pub struct PutBackChangeValues;

impl ControlOperation for PutBackChangeValues {
    type Request = PutBackChangeValuesRequest;
    type Result = ProjectTransactionOnTheWire;
    const METHOD_NAME: &'static str = "put_back_change_values";
    const ONE_LINE_DOC: &'static str = "Put single input values of a pending change back to what they were before it, as one transaction.";
    const AGENT_USAGE_NOTE: &'static str = "Set each input value `values` names back to what it held before the pending change `change`, as one transaction by `author`; the rest of the change stays, and stays pending. `list_pending_changes` then answers the value's `value_now` as its `old_value`. Refused for a value the change did not change, and when every value named is back already.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Graph;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::PUT_BACK_CHANGE_VALUES);
}

/// `duplicate_project_before_change`: duplicate a project as it was before a pending change, to run it beside the project for a before and an after.
pub struct DuplicateProjectBeforeChange;

impl ControlOperation for DuplicateProjectBeforeChange {
    type Request = DuplicateProjectBeforeChangeRequest;
    type Result = DuplicateProjectToolResult;
    const METHOD_NAME: &'static str = "duplicate_project_before_change";
    const ONE_LINE_DOC: &'static str = "Duplicate a project as it was before a pending change, to run it beside the project for a before and an after.";
    const AGENT_USAGE_NOTE: &'static str = "Duplicate the project into `into`, as `duplicate_project` does, with the pending change `change` undone in the duplicate, named `<name> before` and each comp of it under a UUID of its own, which `list_comps` answers, so an edit naming a comp reaches one of the two. The project itself is left as it is. `open_project` runs the duplicate, and `open_viewer` on both shows the picture before and after the change side by side; `close_project` and `delete_project` take it away again. Edits made outside the change are in both. Refused, nothing left at `into`, where the change cannot be undone.";
    const SINCE_CONTRACT_VERSION: u32 = 7;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> =
        Some(worked_examples::DUPLICATE_PROJECT_BEFORE_CHANGE);
}
