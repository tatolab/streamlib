// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

use super::PinLinkMarksOnTheWire;

/// The link a refused operation names, each end as the caller named it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct RefusedGraphLinkOnTheWire {
    /// The output port the link carries from.
    pub source: GraphLinkEndOnTheWire,
    /// The input port the link carries into.
    pub target: GraphLinkEndOnTheWire,
}

/// One end of a link a graph tool names: a node by its UUID, one of its ports, and the member of
/// a bundle port it starts at, if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphLinkEndOnTheWire {
    /// The node's UUID.
    pub node: String,
    /// The port's name.
    pub port: String,
    /// The member of a bundle port the link starts or ends at; absent for the whole port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
}

/// A node a graph transaction added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphTransactionAddedNode {
    /// The open project it was added to, by project id.
    pub project_id: String,
    /// The UUID the runtime made for it.
    pub node: String,
    /// The name it took.
    pub name: String,
    /// The `as` its `add_node` gave it, which later operations of the transaction named it by.
    #[serde(rename = "as", default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Its node type and why the runtime inserted it on a link a `connect` asked for; absent on
    /// a node an operation added.
    #[serde(flatten)]
    pub inserted: Option<InsertedNodeOnTheWire>,
}

/// A node the runtime inserted on a link a `connect` asked for: its node type and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct InsertedNodeOnTheWire {
    /// Its node type, on a node a `connect` inserted.
    pub node_type: String,
    /// Why a `connect` inserted it on its link.
    pub inserted_because: GraphTransactionNodeInsertedBecause,
}

/// Why a `connect` placed a node of its own on the link it asked for, the link carried through
/// it. The set grows: a reason a client does not know reads as `for_another_reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(extend("x-may-grow" = true)))]
#[serde(rename_all = "snake_case")]
pub enum GraphTransactionNodeInsertedBecause {
    /// The two ends' pin types connect only through this built-in convert node.
    ConvertsPinTypes,
    /// The link closes a loop of function nodes, which this `PreviousValue` node breaks.
    ClosesALoop,
    /// A reason this client does not know, which a newer runtime gave: in its answer, or in a
    /// transaction it kept that an older runtime answers from history.
    // `#[serde(other)]` holds only on the last variant, so a new reason goes above this one.
    #[serde(other)]
    ForAnotherReason,
}

/// A labeled group a graph transaction made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphTransactionAddedGroup {
    /// The open project it was made in, by project id.
    pub project_id: String,
    /// The UUID the runtime made for it.
    pub group: String,
    /// Its title.
    pub title: String,
}

/// A canvas note a graph transaction placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphTransactionAddedNote {
    /// The open project it was placed in, by project id.
    pub project_id: String,
    /// The UUID the runtime made for it.
    pub note: String,
}

/// A link a graph transaction made, with the state the comp's graph reads it in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphTransactionConnectedLink {
    /// The open project it was made in, by project id.
    pub project_id: String,
    /// The output port it carries from.
    pub source: GraphLinkEndOnTheWire,
    /// The input port it carries into.
    pub target: GraphLinkEndOnTheWire,
    /// `pending`, `wired` or `error`; absent when the graph could not be read after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Why a link reading `error` will carry nothing, in the refusing end's own words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_reason: Option<String>,
    /// What the link converts and warns of, as the judgment of its two typed ends says.
    #[serde(flatten)]
    pub marks: PinLinkMarksOnTheWire,
    /// Why the link was saved without its two ends being judged, when it was: inside a placed
    /// comp, it reaches a node that runs as no node of its own, or one that is not built to
    /// judge it, such as one whose type is not described.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_judged_because: Option<String>,
}

/// An input a graph transaction set a value on while a link feeds it, so the link's messages
/// are what the node reads until the link is taken out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphTransactionInputOverriddenByALink {
    /// The open project the node is in, by project id.
    pub project_id: String,
    /// The node's UUID.
    pub node: String,
    /// The input set.
    pub input: String,
    /// The UUID of the node the link carries from.
    pub from_node: String,
    /// The output port the link carries from.
    pub from_output: String,
}

/// The saved value of a top-level `GraphInput` that a graph transaction carried into the pin
/// type it chose for it: cast by the one conversion that fits the two types, or given up for the
/// new type's default, which is no saved value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphTransactionSavedValueRetyped {
    /// The open project the `GraphInput` is in, by project id.
    pub project_id: String,
    /// The `GraphInput`'s UUID.
    pub node: String,
    /// The value it saved under its former type.
    pub value_before: serde_json::Value,
    /// The value it saves under its new type, held within its `range`; absent when it gave way to
    /// the new type's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
    /// The node type of the conversion that cast it; absent when none did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cast_by: Option<String>,
    /// Why it gave way to the new type's default; absent when it was cast.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_because: Option<String>,
    /// The node type of each conversion that fits the two types, when it gave way to the default
    /// though one or more fit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conversions_that_fit: Vec<String>,
}

/// The result of a graph tool: the transaction it applied, committed or live.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphTransactionToolResult {
    /// `commit`, written to the graph documents and recorded in history, or `live`, applied
    /// to the running project alone.
    pub mode: String,
    /// The transaction's UUID; absent on a live one, which history never records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transaction: Option<String>,
    /// The commit on the project history's `main` that records it; absent on a live one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Each operation as applied, in order, tagged by its `operation`, its `comp` by
    /// the comp's UUID.
    pub operations: Vec<serde_json::Value>,
    /// Each node it added.
    pub added_nodes: Vec<GraphTransactionAddedNode>,
    /// Each link it made.
    pub connected_links: Vec<GraphTransactionConnectedLink>,
    /// Each labeled group it made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added_groups: Vec<GraphTransactionAddedGroup>,
    /// Each canvas note it placed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added_notes: Vec<GraphTransactionAddedNote>,
    /// Each input it set a value on that a link feeds, whose messages the node reads instead.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overridden_by_links: Vec<GraphTransactionInputOverriddenByALink>,
    /// Each saved value of a `GraphInput` it carried into the pin type it chose for it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_values_retyped: Vec<GraphTransactionSavedValueRetyped>,
}
