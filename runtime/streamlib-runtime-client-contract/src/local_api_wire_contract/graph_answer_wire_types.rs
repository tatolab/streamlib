// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The answer `graph` gives: a comp's graph, its nodes, their ports and the value each input
//! reads, its links and what the runtime keeps on each. The engine builds these types and
//! nothing mirrors them.
//!
//! A port's audio window and stream facts are open JSON here: their types derive another JSON
//! Schema generator than the contract's.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use streamlib_node_schema::NodeClassImportPath;
use streamlib_node_schema::pin_type::{BuiltInPinTypeName, PinAnnotations, ResolvedPin};
use streamlib_node_schema::{ImageStreamFacts, PacketsStreamFacts, PortStreamFacts};

use super::{
    GraphLinkOnTheWire, GraphNodeComponentsOnTheWire, GraphicsFramesInFlight, ProjectClockSpec,
    ProjectConditionOnTheWire,
};

/// `graph`'s answer: the graph of the comp or open project it names, or every open project's
/// graph under the machine's name when it names none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum GraphToolResult {
    /// The graph of the comp or open project `comp` named.
    OneComp(Box<GraphOnTheWire>),
    /// Every open project's graph, when no `comp` was named.
    EveryProject(MachineWideGraphOnTheWire),
}

/// Every open project's graph under the machine's name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct MachineWideGraphOnTheWire {
    /// The machine's name, the first part of `<machine>/<project id>/<node>/<port>`.
    pub machine: String,
    /// Each open project's graph, as a call naming that project answers it.
    pub projects: Vec<GraphOnTheWire>,
}

/// One comp's graph, or an open project's: its spec keys, the comp document's own, with the
/// live keys beside them, so it loads back as a comp document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphOnTheWire {
    /// The UUID of the comp whose document this graph was loaded from, or of the project whose
    /// root it is: a spec key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    /// The name the comp is shown under: a spec key, which its document writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// The id of the open project this graph runs in. Absent until a load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// The clock the project runs on, tagged by its `mode`: a spec key. Absent when it runs on
    /// real time at the default beat, driven by its own timer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<ProjectClockSpec>,
    /// The most frames each node of the project may have on the GPU at once: a spec key. Absent
    /// when that is 2, whether the project names it or names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_frames_in_flight: Option<GraphicsFramesInFlight>,
    /// Whether this is an open project's graph, whose root places each of its comps: a spec
    /// key. Absent for any other graph.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub project_root: bool,
    /// Each top-level comp an open project's root leaves out, since its document does not
    /// read, so the project's other comps still run: a spec key. Absent when none is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comps_that_do_not_read: Vec<CompThatDoesNotRead>,
    /// Every node of the comp's own level.
    pub nodes: Vec<GraphNodeOnTheWire>,
    /// Every link between those nodes' ports.
    pub links: Vec<GraphLinkOnTheWire>,
    /// Every reference edge: a node's input naming another node, read back live from the nodes'
    /// inputs; absent when the graph holds none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<ConfigNodeReferenceEdgeOnTheWire>,
    /// The name of the machine the project runs on, the first part of
    /// `<machine>/<project id>/<node>/<port>`.
    pub machine: String,
    /// Every labeled group of the comp's own level: a spec key, read by nothing that runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<LabeledNodeGroup>,
    /// What Tato Studio draws beside the nodes, its canvas notes, under the studio contract: a
    /// spec key, read by nothing that runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub studio: Option<Value>,
    /// The project's function node pool, rendered as a node is: a live key, absent when no
    /// island runs in it. It is no node of the graph, so it is never a link's end; each link it
    /// carries renders as the link it was given, naming the pool's ports under
    /// `carried_through_the_function_node_pool`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_node_pool: Option<GraphNodeOnTheWire>,
    /// The project's second function node pool, which carries each island that hands a picture,
    /// audio or another heavy message on as it read it, rendered as `function_node_pool` is: a
    /// live key, absent when the project has no such island.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_node_pool_handing_messages_on: Option<GraphNodeOnTheWire>,
    /// Whether the project's graph is loaded and whether it is healthy, apart,
    /// with each diagnostic behind its health: a live key, absent where the graph is no
    /// open project's the runtime holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<ProjectConditionOnTheWire>,
}

/// A labeled group of one level's nodes, which a node joins by naming its `id` as its
/// `studio.group`; it changes nothing that runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LabeledNodeGroup {
    /// The group's UUID, the runtime's from its placement on.
    pub id: String,
    /// The group's title.
    pub title: String,
    /// What the group's nodes do, for the next person who reads the graph.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The color the studio draws the group with.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
}

/// One reference edge: an input of node `node` names node `referenced_node`. It carries no
/// data and is never a link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ConfigNodeReferenceEdgeOnTheWire {
    /// The name of the node whose input holds the reference.
    pub node: String,
    /// The name of the node the reference names.
    pub referenced_node: String,
}

/// A node of a comp's graph, a fragment holding the nodes and links of its graph generator's
/// stored output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphNodeOnTheWire {
    /// The node's UUID: a spec key, kept across every run and restart of its project.
    pub id: String,
    /// The import path of the class this node is.
    #[serde(rename = "type")]
    pub node_type: NodeClassImportPath,
    /// How the node's code runs. Absent on a node whose type nothing registers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<GraphNodeKindOnTheWire>,
    /// The language a function node is written in; absent on every other kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<FunctionNodeLanguageOnTheWire>,
    /// The node's name, unique in its graph and cast to lowercase URL-safe: what a link end, an
    /// exposure and a port address name it by.
    pub name: String,
    /// Every input port and output port.
    pub ports: GraphNodePortsOnTheWire,
    /// The values the node's graph document holds for its inputs, by input name: a sparse map,
    /// so an input it leaves out reads its default. A value set live shows only as its input's
    /// `value`.
    #[serde(default)]
    pub input_values: Map<String, Value>,
    /// What the studio draws the node with: canvas position, group, comment, color.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub studio: Map<String, Value>,
    /// The inputs of a function node that no link feeds, that carry no saved value and that
    /// declare no default; the node holds without evaluating until each has a value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs_waiting_for_a_value: Vec<String>,
    /// The node's live state and counters, by component.
    pub components: GraphNodeComponentsOnTheWire,
    /// What a fragment holds: its graph generator's stored output, each node rendered as this
    /// node is. A spec key, present on a fragment alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fragment: Option<GraphFragmentOnTheWire>,
}

/// How a node's code runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum GraphNodeKindOnTheWire {
    /// A shader on the GPU.
    Shader,
    /// A function evaluated where its reader reads.
    Function,
    /// A class in a process of its own.
    Process,
    /// A graph generator's stored output, flattened into the nodes it holds when it runs.
    Fragment,
}

impl GraphNodeKindOnTheWire {
    /// Every kind a node runs as.
    pub const EVERY_KIND: [Self; 4] = [Self::Shader, Self::Function, Self::Process, Self::Fragment];

    /// The name a reader reads this kind under.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Shader => "shader",
            Self::Function => "function",
            Self::Process => "process",
            Self::Fragment => "fragment",
        }
    }
}

/// The language a function node is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum FunctionNodeLanguageOnTheWire {
    /// Python.
    Python,
    /// Rust.
    Rust,
}

impl FunctionNodeLanguageOnTheWire {
    /// Every language a function node is written in.
    pub const EVERY_LANGUAGE: [Self; 2] = [Self::Python, Self::Rust];

    /// The name a reader reads this language under.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Rust => "rust",
        }
    }
}

/// The nodes and links a fragment holds, each link end naming a node of the fragment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphFragmentOnTheWire {
    /// Every node of the fragment, a fragment it holds rendered as a container in turn.
    pub nodes: Vec<GraphNodeOnTheWire>,
    /// Every link between those nodes' ports.
    pub links: Vec<GraphLinkOnTheWire>,
    /// Every labeled group of the fragment's nodes, made by its graph generator.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<LabeledNodeGroup>,
    /// What Tato Studio draws beside the fragment's nodes, its canvas notes, under the studio
    /// contract: a comp's own canvas, when the fragment places one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub studio: Option<Value>,
}

/// A node's input ports and output ports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphNodePortsOnTheWire {
    /// The ports that receive data, each with the value it reads while unlinked.
    pub inputs: Vec<GraphNodePortOnTheWire>,
    /// The ports that send data.
    pub outputs: Vec<GraphNodePortOnTheWire>,
}

/// One port of a node of a comp's graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct GraphNodePortOnTheWire {
    /// The port's name.
    pub name: String,
    /// What the port carries, as declared beside it.
    #[serde(default)]
    pub description: String,
    /// What a person calls the port, as its author sets it; absent on a port called by its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Always `data`, served until the contract's version changes; how a port's messages are
    /// read is its `flow`.
    #[serde(default)]
    pub port_kind: PortKindOnTheWire,
    /// The delivery profile an input port reads by, `newest` or `ordered`: the one it declares,
    /// else its pin's default; null on an output port.
    pub delivery_profile: Option<String>,
    /// The samples each link into this input port may hold beyond its mailbox, declared;
    /// absent on a port that takes the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub borrow_quota: Option<usize>,
    /// The window contract an audio input port declares, tagged by `resolved_from`; absent on
    /// a port that declares none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "json-schema", schemars(with = "Option<Value>"))]
    pub audio_window: Option<streamlib_node_schema::AudioWindowContract>,
    /// The stream facts this output port carries now, tagged by the name of the port's pin type
    /// as `type`; absent on a port that states none, and on one whose pin type they do not
    /// describe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "json-schema", schemars(with = "Option<Value>"))]
    pub stream_facts: Option<PortStreamFactsOnTheWire>,
    /// `false` on a port whose values no pin type checks; absent on every other port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values_checked: Option<bool>,
    /// The value this input reads while nothing is linked into it and no value is set on its
    /// node, null when it declares a null default; absent on a port that declares none.
    #[serde(
        default,
        deserialize_with = "a_value_that_may_be_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub pin_default: Option<Value>,
    /// The pin type the port carries, resolved, as `pin_type`, and its flow, as `flow`. Both
    /// are absent on a port whose type is not one type yet: one typed `any` or `one_of`, or one
    /// whose type another port sets.
    #[serde(flatten)]
    pub pin: Option<ResolvedPin>,
    /// What the port's pin states besides its type, such as its range, its unit and the control
    /// that sets it. Of it, only its meaning decides a link, where a node type states that it
    /// converts one meaning into another. It is as its node type declares it, and on a
    /// `GraphInput`'s `value` input, as that node's other inputs state it. Absent on a port that
    /// states none.
    #[serde(default, skip_serializing_if = "PinAnnotations::is_empty")]
    pub annotations: PinAnnotations,
    /// On an input, whether a link may end at it: `false` on an input of a type no message
    /// carries, and every input its node is handed on a `GraphInput`, `GraphOutput`,
    /// `SetVariable` or `GetVariable`. Absent on an output, on the `value` port of a graph
    /// interface or graph variable, and on an input value of a placed comp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes_a_wire: Option<bool>,
    /// On an input, the value it reads while unlinked, as `value`, and where that value comes
    /// from, as `value_comes_from`; on a bundle input, each member's, as `member_values`. All
    /// are absent on an input that takes no stored value and no link feeds, and on an output.
    #[serde(flatten, deserialize_with = "a_read_only_when_either_key_is_present")]
    pub value_read: Option<InputValueReadOnTheWire>,
    /// The slot of the node type's pin group this port belongs to; absent on a port of no
    /// group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_group_slot: Option<PinGroupSlotOnTheWire>,
    /// On the input named after one of the node type's pin groups, the group whose slots it
    /// counts, as `describe_node_types` lists it; absent on every other port. A node holding no
    /// slot of the group still marks it, so a reader tells the count apart from a plain integer
    /// input without describing the node type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts_the_pin_group: Option<String>,
}

/// An output port's stream facts as `graph` serves them, tagged by the name of the port's pin
/// type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PortStreamFactsOnTheWire {
    /// The facts of a stream of frames.
    Texture(ImageStreamFacts),
    /// The facts of a stream of encoded video.
    EncodedVideo(PacketsStreamFacts),
    /// The facts of a stream of encoded audio.
    EncodedAudio(PacketsStreamFacts),
}

impl PortStreamFactsOnTheWire {
    /// `facts` as a port of `pin` carries them, tagged by its pin type; `None` when the port has
    /// no pin type or one they do not describe.
    pub fn of_the_facts_on_a_port_of(
        facts: PortStreamFacts,
        pin: Option<&ResolvedPin>,
    ) -> Option<Self> {
        let pin_type = facts.the_pin_type_they_describe(&pin?.pin_type)?;
        match (pin_type, facts) {
            (BuiltInPinTypeName::Texture, PortStreamFacts::Image(image)) => {
                Some(Self::Texture(image))
            }
            (BuiltInPinTypeName::EncodedVideo, PortStreamFacts::Packets(packets)) => {
                Some(Self::EncodedVideo(packets))
            }
            (BuiltInPinTypeName::EncodedAudio, PortStreamFacts::Packets(packets)) => {
                Some(Self::EncodedAudio(packets))
            }
            _ => None,
        }
    }
}

/// The slot of a pin group a port belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct PinGroupSlotOnTheWire {
    /// The group's name, as `describe_node_types` lists it.
    pub group: String,
    /// The slot's index, from 0.
    pub slot: usize,
    /// The pin's name in the slot.
    pub pin: String,
}

/// The kind a port was once declared as; every port is `data`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum PortKindOnTheWire {
    /// Every port.
    #[default]
    Data,
    /// No port is declared so any more.
    Event,
    /// No port is declared so any more.
    Control,
}

/// The value one input reads while no link feeds it, and where it comes from: no `value` and
/// `value_comes_from` `wire` when a link feeds it, `value` null and no `value_comes_from` when it
/// reads nothing. A bundle input reads each member alone, as `member_values`, in place of both.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct InputValueReadOnTheWire {
    /// The value it reads, null when it reads nothing; absent when a link feeds it, and on a
    /// bundle input.
    #[serde(
        default,
        deserialize_with = "a_value_that_may_be_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub value: Option<Value>,
    /// Where the value comes from; absent when it reads nothing, and on a bundle input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_comes_from: Option<InputValueComesFromOnTheWire>,
    /// On a bundle input, the value each member reads and where it comes from, in the order the
    /// bundle declares its members; absent on every other input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_values: Option<Vec<BundleMemberValueReadOnTheWire>>,
}

/// The value one member of a bundle input reads, resolved alone: `wire`, with no `value`, when a
/// link ends at the member or at the whole input; else its live value, else its saved one, else
/// its default; `value` null and no `value_comes_from` when it reads nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct BundleMemberValueReadOnTheWire {
    /// The member, by the name the bundle declares.
    pub member: String,
    /// The value it reads, null when it reads nothing; absent when a link feeds it.
    #[serde(
        default,
        deserialize_with = "a_value_that_may_be_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub value: Option<Value>,
    /// Where the value comes from; absent when it reads nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_comes_from: Option<InputValueComesFromOnTheWire>,
}

/// A `value` present on the wire, null among them: only an absent one reads as `None`.
pub(super) fn a_value_that_may_be_null<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Value::deserialize(deserializer).map(Some)
}

/// A port's `value` and `value_comes_from`, read only when either key is present: an output, or
/// an input that takes no stored value and no link feeds, reads none.
fn a_read_only_when_either_key_is_present<'de, D>(
    deserializer: D,
) -> Result<Option<InputValueReadOnTheWire>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let read = InputValueReadOnTheWire::deserialize(deserializer)?;
    Ok(
        (read.value.is_some() || read.value_comes_from.is_some() || read.member_values.is_some())
            .then_some(read),
    )
}

/// Where the value an input reads comes from, as `graph` renders it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum InputValueComesFromOnTheWire {
    /// A value set live, which no document holds.
    Live,
    /// The value the comp's document holds.
    Saved,
    /// The default the input declares.
    Default,
    /// A link feeds the input; it holds no value.
    Wire,
}

/// A top-level comp an open project's root leaves out, since its document does not read, so the
/// project's other comps still run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CompThatDoesNotRead {
    /// The comp's name, as the root would place it.
    pub comp: String,
    /// Why its document does not read.
    pub why: String,
}
