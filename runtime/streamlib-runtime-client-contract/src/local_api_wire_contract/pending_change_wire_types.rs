// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What an author's edits for one request changed, held as one change until it is accepted or
//! undone.

use serde::{Deserialize, Serialize};

/// The changes of a project neither accepted nor undone, as `list_pending_changes` answers them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ListPendingChangesToolResult {
    /// Each pending change, by its first edit, oldest first.
    pub changes: Vec<PendingChangeOnTheWire>,
}

/// Every edit made for one request, as one change: what it comes to, with an edit a later one
/// of the same change took back left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PendingChangeOnTheWire {
    /// The id of the request, which names the change to `accept_change`, `undo_change`,
    /// `put_back_change_values` and `duplicate_project_before_change`.
    pub change: String,
    /// The request, in the words its first edit carried.
    pub request_text: String,
    /// `person`, `agent` or `runtime`: who made its first edit.
    pub author_kind: String,
    /// The name of who made its first edit, as history shows it.
    pub author_name: String,
    /// The UUID of each transaction it holds, oldest first.
    pub transactions: Vec<String>,
    /// Each node it added.
    pub nodes_added: Vec<PendingChangeNodeOnTheWire>,
    /// Each node it removed.
    pub nodes_removed: Vec<PendingChangeNodeOnTheWire>,
    /// Each link it made, the links its new nodes came with among them.
    pub links_added: Vec<PendingChangeLinkOnTheWire>,
    /// Each link it took out, the links of the nodes it removed among them.
    pub links_removed: Vec<PendingChangeLinkOnTheWire>,
    /// Each input value it changed on a node that was there before it and still is.
    pub values_changed: Vec<PendingChangeValueOnTheWire>,
    /// Everything else it did, in order, as history records it, each tagged by its `operation`:
    /// a renamed node, a canvas note, an imported asset, a written file.
    pub other_operations: Vec<serde_json::Value>,
}

/// One node a pending change added or removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PendingChangeNodeOnTheWire {
    /// The UUID of the comp asset whose graph the node is in.
    pub comp: String,
    /// The node's UUID.
    pub node: String,
    /// The node's name.
    pub name: String,
    /// The import path of the node's type.
    #[serde(rename = "type")]
    pub node_type: String,
}

/// One link a pending change made or took out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PendingChangeLinkOnTheWire {
    /// The UUID of the comp asset whose graph the link is in.
    pub comp: String,
    /// The UUID of the node it carries from.
    pub source_node: String,
    /// The output port it carries from.
    pub source_port: String,
    /// The member of that output it carries alone, when it carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_member: Option<String>,
    /// The UUID of the node it carries into.
    pub target_node: String,
    /// The input port it carries into.
    pub target_port: String,
    /// The member of that input it carries alone, when it carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_member: Option<String>,
}

/// One input value a pending change changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PendingChangeValueOnTheWire {
    /// The UUID of the comp asset whose graph the node is in.
    pub comp: String,
    /// The node's UUID.
    pub node: String,
    /// The input the value is on.
    pub input: String,
    /// The member of a bundle input the value is of; absent for the whole input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    /// The value before the change; `null` where the input held none and read its default.
    pub old_value: Option<serde_json::Value>,
    /// The value the change left; `null` where it took the value off.
    pub new_value: Option<serde_json::Value>,
    /// The value the input holds now: `old_value` once it is put back, another when a later
    /// edit set it.
    pub value_now: Option<serde_json::Value>,
}
