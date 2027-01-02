// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the runtime keeps on a node as `graph` answers it: its state and why, its counters, and
//! where and how its code runs.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    DiagnosticOnTheWire, GraphInterfacePortOnTheWire, GraphVariableOnTheWire,
    NodeBackgroundWorkOnTheWire, NodeHealthOnTheWire,
};

/// What the runtime keeps on a node, each under its own key. `failed_because`,
/// `process_raising_because` and `not_ready_because` are always present, null when unset; every
/// other key is absent where the node keeps nothing of that kind.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphNodeComponentsOnTheWire {
    /// The node's state now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<NodeStateOnTheWire>,
    /// Why the node failed, while its state is `Error`; null on a node that has not failed.
    #[cfg_attr(
        feature = "json-schema",
        schemars(required, schema_with = "a_string_or_null")
    )]
    pub failed_because: Option<String>,
    /// What the node's `process()` keeps raising, while it does; null once a call runs cleanly.
    #[cfg_attr(
        feature = "json-schema",
        schemars(required, schema_with = "a_string_or_null")
    )]
    pub process_raising_because: Option<String>,
    /// Why a running node is not ready, in its own words, while it says so; null once it
    /// reports itself ready.
    #[cfg_attr(
        feature = "json-schema",
        schemars(required, schema_with = "a_string_or_null")
    )]
    pub not_ready_because: Option<String>,
    /// Whether the node is healthy, read from its state and why; absent where the node keeps
    /// no state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<NodeHealthOnTheWire>,
    /// Each problem behind the node's health, placed on the node; absent while it is healthy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<DiagnosticOnTheWire>,
    /// On a node in a helper process of its own, the helper processes started for it since its
    /// project loaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper_process_restarts: Option<HelperProcessRestartsOnTheWire>,
    /// The node's counters: the bags lost on its inbound links and refused and sent on its
    /// output ports, and the timings it reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<NodeMetricsOnTheWire>,
    /// `true` on a node a removal is deleting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_deletion: Option<bool>,
    /// Whether the node's thread has signaled it is ready, and has been told to continue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_barrier: Option<NodeReadyBarrierOnTheWire>,
    /// The channel the node's thread is told to shut down on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutdown_channel: Option<NodeShutdownChannelOnTheWire>,
    /// The thread the node runs on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_handle: Option<NodeThreadHandleOnTheWire>,
    /// The node's instance in the runtime's own process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_instance: Option<NodeInstanceOnTheWire>,
    /// Where a function node is evaluated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<FunctionNodeHostOnTheWire>,
    /// Whether the helper that last evaluated a function node ran it compiled; absent until one
    /// reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_compiled: Option<bool>,
    /// The shader nodes evaluated with this one as one island.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fused_group: Option<ShaderNodeFusedGroupOnTheWire>,
    /// On a stateful function node, each field of the state its project carries now, by field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_node_state: Option<Map<String, Value>>,
    /// On a graph interface node, the port of the comp it declares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_interface: Option<GraphInterfacePortOnTheWire>,
    /// On a graph variable's node, the variable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_variable: Option<GraphVariableOnTheWire>,
    /// What the node holds inside it, as it last reported: a scene's prims, say, one row each,
    /// parents before their children; absent on a node that reports none, and from a graph asked
    /// for `without_contents`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contents: Option<Arc<[NodeContentsRowOnTheWire]>>,
    /// How much the node holds inside it and which report of it that is, for a client that reads
    /// the rows themselves with `read_node_contents`; absent on a node that reports none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contents_held: Option<NodeContentsHeldOnTheWire>,
    /// The work the node does in the background while it runs, as it last reported, in the order
    /// each piece last began; absent on a node that reports none. Work the node left unfinished
    /// when it stopped or failed is gone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub background_work: Vec<NodeBackgroundWorkOnTheWire>,
}

/// How much a node holds inside it, and which report of it that is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeContentsHeldOnTheWire {
    /// How many rows the node's contents are.
    pub rows: u64,
    /// The report the rows are of: another once the node reports other rows, and never one it
    /// had before.
    pub revision: String,
}

/// The `read_node_contents` operation's result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ReadNodeContentsToolResult {
    /// The report the rows are of, as `contents_held` names it in `graph`; null for a node that
    /// reports none.
    #[cfg_attr(
        feature = "json-schema",
        schemars(required, schema_with = "a_string_or_null")
    )]
    pub revision: Option<String>,
    /// What the node holds inside it, as it last reported, parents before their children.
    pub contents: Arc<[NodeContentsRowOnTheWire]>,
}

/// One thing a node holds inside it, such as a prim of a scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeContentsRowOnTheWire {
    /// Where it sits among the node's contents, `/`-separated from the top, such as
    /// `/World/Chair`; a row's parent is the row whose path is its own less the last part.
    pub path: String,
    /// What kind of thing it is, in the node's own words, such as `Xform` or `Mesh`; empty
    /// where the node names none.
    pub kind: String,
    /// Its properties a client shows and edits, by name, such as `translate`; empty where it
    /// has none.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub properties: Map<String, Value>,
    /// Its properties a wire into the node drives, by name, each with the element of the
    /// node's input that drives it; empty where a wire drives none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub wired: BTreeMap<String, WiredPropertyOnTheWire>,
    /// What a client shows each of its properties as, by name; empty where the node describes
    /// none, and a property it leaves out is shown by its value alone.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub described: BTreeMap<String, PropertyDescriptionOnTheWire>,
    /// The path of another row whose properties a client shows with this one's, such as the
    /// material an object of a scene is drawn with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub also_shows: Option<String>,
}

/// What a client shows a property of a node's contents row as.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PropertyDescriptionOnTheWire {
    /// What a person reads it as, such as `Specular Roughness`.
    pub label: String,
    /// What kind of value it takes.
    pub kind: PropertyKindOnTheWire,
    /// What it is shown among, such as `Specular`; absent where it belongs to no group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The value it has until one is set, in the shape its value takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// The least a control for it goes to, for each of its numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<f64>,
    /// The most a control for it goes to, for each of its numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum: Option<f64>,
}

/// What kind of value a property of a node's contents row takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PropertyKindOnTheWire {
    /// One number.
    Number,
    /// One whole number.
    Integer,
    /// `true` or `false`.
    Toggle,
    /// Three linear Rec. 709 components, red, green and blue, or four with an alpha.
    Color,
    /// Two, three or four numbers.
    Vector,
    /// `{"texture": <file>}`: a picture.
    Image,
}

/// Where the wire driving a node's contents row's property comes in: an element of one of the
/// node's pin groups, such as a Material's `inputs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct WiredPropertyOnTheWire {
    /// The node's input the wire comes in on, by name, such as `inputs`.
    pub input: String,
    /// Which element of that input, from 0.
    pub element: u32,
}

/// The schema of a string that is always present and may be null.
#[cfg(feature = "json-schema")]
fn a_string_or_null(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({ "type": ["string", "null"] })
}

/// A node's state as `graph` renders it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub enum NodeStateOnTheWire {
    /// Waiting to be started.
    Pending,
    /// Prepared, its `setup` not yet run.
    Idle,
    /// Running.
    Running,
    /// Shutting down.
    Stopping,
    /// Stopped.
    Stopped,
    /// Failed; `graph` says why.
    Error,
    /// Its helper process died on its own and a new one starts after a backoff.
    Restarting,
}

/// The helper processes started for a node since its project loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct HelperProcessRestartsOnTheWire {
    /// New helper processes started since the project loaded.
    pub restart_count: u32,
    /// The last death's exit and the end of its standard error; null before the first.
    pub last_exit_reason: Option<String>,
}

/// A node's counters, each by the link or the port it counts on, and the timings it reports.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeMetricsOnTheWire {
    /// The bags lost on every inbound link, summed.
    pub frames_dropped: u64,
    /// The bags lost on each inbound link, by link id.
    pub dropped_bags_by_link: BTreeMap<String, u64>,
    /// The bags refused at the ceiling on each output port with a channel, by port.
    pub refused_bags_by_output_port: BTreeMap<String, u64>,
    /// The bags sent on each output port with a channel, by port: what the losses downstream
    /// are counted against.
    pub written_bags_by_output_port: BTreeMap<String, u64>,
    /// The samples discarded on each inbound link into a windowed port, by link id; absent when
    /// none was.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub discarded_samples_by_link: BTreeMap<String, u64>,
    /// The groups given up upstream on each output port whose writer gave one up, by port;
    /// absent when none was.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub given_up_groups_by_output_port: BTreeMap<String, u64>,
    /// What moved this function node out of its readers' islands into a process of its own;
    /// absent on a node never moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoted_out_of_its_readers_islands: Option<FunctionNodePromotionOnTheWire>,
    /// The timings the node reports, such as its whole frame and each part of it, each averaged over
    /// the last second, in the order the node first reported each; absent when it reports none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timings: Vec<NodeTimingOnTheWire>,
    /// How long the graphics card took over what the node submitted, as the engine measures it
    /// when the node next asks something of the card; absent where it measured none in the last ten
    /// seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_time: Option<NodeGraphicsTimeOnTheWire>,
}

/// How long the graphics card took over what a node submitted: the time that went by there, with
/// its waits and the work it ran beside it, so nodes sharing the card may add up to more than all
/// of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeGraphicsTimeOnTheWire {
    /// Of every list of passes one frame of the node submitted; rays a helper process traces
    /// outside one are not in it.
    pub each_frame: ElapsedTimesOnTheWire,
    /// Of each pass, in the order the node first ran each; those of one name in a frame are added
    /// together, and those past 256 names go by `other passes`.
    pub passes: Vec<NodeGraphicsPassOnTheWire>,
}

/// How long the graphics card took over one pass of a node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeGraphicsPassOnTheWire {
    /// The name the node gave it, or `pass 2` for the second of those it left unnamed.
    pub name: String,
    pub times: ElapsedTimesOnTheWire,
}

/// How long something took over the last seconds, in milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ElapsedTimesOnTheWire {
    /// The average over the last whole second it ran in.
    pub average_ms: f64,
    /// The time half of those of the last ten seconds were within, to a sixteenth of it.
    pub median_ms: f64,
    /// The time 99 in 100 of those of the last ten seconds were within, to a sixteenth of it.
    pub ninety_ninth_percentile_ms: f64,
}

/// One timing a node reports, averaged over the last second.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeTimingOnTheWire {
    /// What the node timed, in its own words, such as `frame` or `shadow`.
    pub name: String,
    /// The average time it took over the last second, in milliseconds.
    pub average_ms: f64,
}

/// What moved a function node out of its readers' islands into a process of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct FunctionNodePromotionOnTheWire {
    /// The times it was moved; a node is moved once.
    pub promotions: u32,
    /// The name in the graph of the reader whose helper the node crashed or stalled.
    pub after_crashing_the_helper_of: String,
    /// Why that helper was lost, as its death was reported.
    pub reason: String,
}

/// Whether a node's thread has signaled it is ready, and has been told to continue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeReadyBarrierOnTheWire {
    /// Whether the node's thread signaled it is ready.
    pub ready_signaled: bool,
    /// Whether the node's thread was told to continue.
    pub continue_received: bool,
}

/// The channel a node's thread is told to shut down on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeShutdownChannelOnTheWire {
    /// Whether the node's thread has taken the channel's receiver.
    pub receiver_taken: bool,
}

/// The thread a node runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeThreadHandleOnTheWire {
    /// The thread's id, as the runtime prints it.
    pub thread_id: String,
    /// The thread's name.
    pub thread_name: String,
}

/// A node's instance in the runtime's own process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeInstanceOnTheWire {
    /// The strong references held to the instance.
    pub arc_strong_count: usize,
    /// The weak references held to the instance.
    pub arc_weak_count: usize,
}

/// Where a function node is evaluated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FunctionNodeHostOnTheWire {
    /// Inside the read of each reader named, by node id.
    InsideTheReadOf(Vec<String>),
    /// In a helper process of its own.
    InAHelperProcessOfItsOwn,
}

/// The shader nodes one evaluator runs as one island, and how its evaluations cut them into
/// kernels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ShaderNodeFusedGroupOnTheWire {
    /// The node that evaluates the island.
    pub evaluated_by: String,
    /// The island's members, by name, in evaluation order.
    pub members: Vec<String>,
    /// The members each kernel of the last evaluation fused, by name; null before the first.
    pub kernels: Option<Vec<Vec<String>>>,
    /// The submissions every evaluation so far recorded.
    pub submissions: u64,
    /// The dispatches every evaluation so far recorded.
    pub dispatches: u64,
}
