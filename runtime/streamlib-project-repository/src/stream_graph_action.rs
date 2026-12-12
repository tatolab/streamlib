// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The actions on a stream's graph every caller sends, and their argument descriptions.

#[cfg(feature = "mcp-tool-json-schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::StudioCanvasPair;

/// How a graph action's `stream` is described to its caller.
pub const GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION: &str = "The stream the edit is to: the stream id `list_streams` answers as `stream`, or its stream asset's UUID, the `asset` its graph document holds, which `list_streams` reports as its `location`'s `stream_asset`. A string in UUID form names a stream asset, and any other a stream id. A name that matches no stream the runtime holds is refused with `stream_not_found`, naming the ones it holds.";
/// How a graph action's `level` is described to its caller.
pub const GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION: &str = "The subgraph the edit is inside, as the path of fragment node UUIDs from the stream's own level inward, each one `graph` lists as an `id` at the level before it; omit it, or send `[]`, for the stream's own level. Each node on the path places a stream of the project, and the edit is made on the document of the stream the last one places, which every stream placing it takes; the edit is made with `mode` `commit`. A graph generator's output is refused until `unlock_subgraph`, and a stream placed from an import is edited in the import's own project.";
/// How a graph action's `node` is described to its caller.
pub const GRAPH_EDIT_NODE_ARGUMENT_DESCRIPTION: &str = "The node, by the UUID `graph` lists as its `id` and `add_node` answers; in `transact`, also the `as` of a node an earlier `add_node` of the same transaction adds.";
/// How `import_graph_generator`'s `generator` is described to its caller.
pub const IMPORT_GRAPH_GENERATOR_GENERATOR_ARGUMENT_DESCRIPTION: &str = "The graph generator by its import path, `<module>:<function>`, a `@graph_generator` function the stream's own interpreter imports from its project, e.g. `generators.looks:soft_look`.";
/// How `import_graph_generator`'s `name` is described to its caller.
pub const IMPORT_GRAPH_GENERATOR_NAME_ARGUMENT_DESCRIPTION: &str = "The fragment node's name, cast to lowercase URL-safe; the generator's own name when omitted. A top-level fragment of that name is refreshed, and any other node of that name refuses the import.";
/// How a group action's `group` is described to its caller.
pub const GROUP_ARGUMENT_DESCRIPTION: &str =
    "The labeled group, by the UUID `graph` lists under `groups` and `add_group` answers.";
/// How a group's `title` is described to its caller.
pub const GROUP_TITLE_ARGUMENT_DESCRIPTION: &str =
    "The group's title, which Tato Studio draws on its frame.";
/// How a group's `description` is described to its caller.
pub const GROUP_DESCRIPTION_ARGUMENT_DESCRIPTION: &str =
    "What the group's nodes do, for the next person who reads the graph.";
/// How a group's `color` is described to its caller.
pub const GROUP_COLOR_ARGUMENT_DESCRIPTION: &str =
    "The color Tato Studio draws the group's frame with, e.g. `#3b82f6`.";
/// How `use_dependency_stream`'s `project` is described to its caller.
pub const DEPENDENCY_PROJECT_ARGUMENT_DESCRIPTION: &str = "The imported project, by the UUID `add_dependency` answers and `tatolab-project.json` lists under `dependencies`.";
/// How `use_dependency_stream`'s `dependency_stream` is described to its caller.
pub const DEPENDENCY_STREAM_ARGUMENT_DESCRIPTION: &str = "The imported project's stream, by its stream asset's UUID, the `asset` its graph document under `imports/<folder>/` holds.";
/// How `use_dependency_stream`'s `name` is described to its caller.
pub const DEPENDENCY_STREAM_NAME_ARGUMENT_DESCRIPTION: &str = "The fragment node's name, cast to lowercase URL-safe; the stream's own name when omitted. Any node of that name already in the graph refuses the placement.";

/// How `set_node_input_value`'s `input` is described to its caller.
pub const NODE_INPUT_ARGUMENT_DESCRIPTION: &str = "The input's name, as `graph` lists it under the node's `ports.inputs`, or an input the node is handed among its `input_values`.";
/// How `set_node_input_value`'s `value` is described to its caller.
pub const NODE_INPUT_VALUE_ARGUMENT_DESCRIPTION: &str = "The value the input holds while no link feeds it, in its pin type's stored form; a link into the input wins over it. Omit it, or send `null`, to take the value off, so the input reads its declared default. A value the input does not take is refused with `input_value_not_valid`, never clamped.";
/// How a node's `studio` is described to its caller.
pub const NODE_STUDIO_FIELDS_ARGUMENT_DESCRIPTION: &str = "What Tato Studio draws the node with, under the studio contract: `position` an `[x, y]` pair of numbers, `group` a labeled group's UUID, `comment` and `color` strings, `collapsed` a bool, and anything else a client keeps under `metadata`, an object kept as given. A key of the wrong shape, or any other key, is refused by name.";
/// How a note action's `note` is described to its caller.
pub const NOTE_ARGUMENT_DESCRIPTION: &str =
    "The canvas note, by the UUID `graph` lists under `notes` and `add_note` answers.";
/// How a note's `text` is described to its caller.
pub const NOTE_TEXT_ARGUMENT_DESCRIPTION: &str =
    "What the note says, for the next person who reads the graph.";
/// How a note's `position` is described to its caller.
pub const NOTE_POSITION_ARGUMENT_DESCRIPTION: &str =
    "Where the note's top-left corner sits on the canvas, an `[x, y]` pair of numbers.";
/// How a note's `size` is described to its caller.
pub const NOTE_SIZE_ARGUMENT_DESCRIPTION: &str =
    "The note's width and height on the canvas, a `[width, height]` pair of numbers.";

/// One end of a link a graph action names: a node, one of its ports, and the member of a bundle
/// port it starts or ends at, if any.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "mcp-tool-json-schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StreamGraphActionLinkEnd {
    #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_NODE_ARGUMENT_DESCRIPTION))]
    pub node: String,
    #[cfg_attr(
        feature = "mcp-tool-json-schema",
        schemars(description = "The port's name, as `graph` lists it under the node's `ports`.")
    )]
    pub port: String,
    #[cfg_attr(
        feature = "mcp-tool-json-schema",
        schemars(
            description = "The member of a bundle port the link starts or ends at, as `graph` lists it under the port's `pin_type`; omitted for the whole port. A bundle input is fed either whole or member by member, and the node reads one bundle built from the newest value of each member."
        )
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
}

/// The stream a graph edit is to, as its caller named it: by the stream id `list_streams`
/// answers, or by its stream asset's UUID. One string on the wire: a string in UUID form names
/// the stream asset, and any other a stream id, since a stream id the runtime makes ends in six
/// hex digits where a UUID ends in twelve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphEditStream {
    /// The stream asset, by the UUID its graph document holds as `asset`.
    StreamAsset(Uuid),
    /// The stream, by the stream id `list_streams` answers.
    StreamId(String),
}

impl From<Uuid> for GraphEditStream {
    fn from(stream_asset: Uuid) -> Self {
        Self::StreamAsset(stream_asset)
    }
}

impl GraphEditStream {
    /// The stream `named` names: its stream asset when it is in UUID form, and a stream id
    /// otherwise.
    pub fn parse(named: String) -> Self {
        match Uuid::parse_str(&named) {
            Ok(stream_asset) => Self::StreamAsset(stream_asset),
            Err(_) => Self::StreamId(named),
        }
    }
}

impl std::fmt::Display for GraphEditStream {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StreamAsset(stream_asset) => stream_asset.fmt(formatter),
            Self::StreamId(stream_id) => stream_id.fmt(formatter),
        }
    }
}

impl Serialize for GraphEditStream {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for GraphEditStream {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::parse)
    }
}

#[cfg(feature = "mcp-tool-json-schema")]
impl JsonSchema for GraphEditStream {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        "GraphEditStream".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "string" })
    }
}

/// One action on a stream's graph, as every caller sends it and history records it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "mcp-tool-json-schema", derive(JsonSchema))]
#[cfg_attr(
    feature = "mcp-tool-json-schema",
    schemars(rename = "StreamGraphAction")
)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum StreamGraphAction<Stream = Uuid> {
    /// Place a node, answering the UUID the runtime makes for it.
    AddNode {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[serde(rename = "type")]
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "The node's type by its import path, e.g. `nodes.grayscale_effect:GrayscaleEffect`, as `graph` reports it and `list_node_types` lists it."
            )
        )]
        node_type: String,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "The node's name, a label: cast to lowercase URL-safe and refused when another node has it. Omit it for the type's short name, cast, with the next free `-2`, `-3` …"
            )
        )]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = NODE_STUDIO_FIELDS_ARGUMENT_DESCRIPTION
            )
        )]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        studio: Option<Map<String, Value>>,
        #[serde(rename = "as")]
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "A label later operations of the same transaction name the node by, before its UUID is known."
            )
        )]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// Take a node out, with every link it has.
    RemoveNode {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_NODE_ARGUMENT_DESCRIPTION))]
        node: String,
    },
    /// Link an output port to an input port. A link that would close a loop of function nodes
    /// with no `PreviousValue` node in it adds one and runs through it.
    Connect {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(description = "The output port the link carries from.")
        )]
        source: StreamGraphActionLinkEnd,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(description = "The input port the link carries into.")
        )]
        target: StreamGraphActionLinkEnd,
    },
    /// Take out the link between two ports.
    Disconnect {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(description = "The output port the link carries from.")
        )]
        source: StreamGraphActionLinkEnd,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(description = "The input port the link carries into.")
        )]
        target: StreamGraphActionLinkEnd,
    },
    /// Give a node another name.
    RenameNode {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_NODE_ARGUMENT_DESCRIPTION))]
        node: String,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "The node's new name: cast to lowercase URL-safe, refused when another node has it."
            )
        )]
        name: String,
    },
    /// Replace a node's studio fields whole.
    SetStudioFields {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_NODE_ARGUMENT_DESCRIPTION))]
        node: String,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = NODE_STUDIO_FIELDS_ARGUMENT_DESCRIPTION
            )
        )]
        studio: Map<String, Value>,
    },
    /// Run one of the project's graph generators and place what it builds as a fragment, or
    /// refresh the fragment of that name with a fresh run.
    ImportGraphGenerator {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = IMPORT_GRAPH_GENERATOR_GENERATOR_ARGUMENT_DESCRIPTION))]
        generator: String,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = IMPORT_GRAPH_GENERATOR_NAME_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "as")]
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "A label later operations of the same transaction name the fragment node by, before its UUID is known."
            )
        )]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// Make a labeled group of nodes of one level of the stream.
    AddGroup {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GROUP_TITLE_ARGUMENT_DESCRIPTION))]
        title: String,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GROUP_DESCRIPTION_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GROUP_COLOR_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "The nodes that join it, each as `node` names one; a node of another group is refused."
            )
        )]
        nodes: Vec<String>,
    },
    /// Set a labeled group's title, description or color.
    SetGroupFields {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GROUP_ARGUMENT_DESCRIPTION))]
        group: String,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GROUP_TITLE_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GROUP_DESCRIPTION_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GROUP_COLOR_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// Place a stream of an imported project as a fragment node referencing it.
    UseDependencyStream {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = DEPENDENCY_PROJECT_ARGUMENT_DESCRIPTION))]
        project: String,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = DEPENDENCY_STREAM_ARGUMENT_DESCRIPTION))]
        dependency_stream: String,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = DEPENDENCY_STREAM_NAME_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "as")]
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "A label later operations of the same transaction name the fragment node by, before its UUID is known."
            )
        )]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// Save nodes of one level of the stream, and the links between them, as a new stream of the
    /// project, `streams/<name>.graph.json`, and place it where they were, each link that crossed
    /// the selection carried through a `GraphInput` or `GraphOutput` of the new stream.
    CollapseSelectionIntoSubgraph {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "The nodes collapsed, each as `node` names one, all of the level `level` names and none of that level's own `GraphInput` or `GraphOutput` nodes."
            )
        )]
        nodes: Vec<String>,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "The subgraph node's name, lowercase URL-safe, and the new stream's, `streams/<name>.graph.json`; refused when a node outside the selection or a stream of the project has it."
            )
        )]
        name: String,
        #[serde(rename = "as")]
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "A label later operations of the same transaction name the subgraph node by, before its UUID is known."
            )
        )]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// Replace a subgraph node of one level of the stream with the nodes and links it places, as
    /// plain nodes no refresh or edit of a placed stream reaches.
    UnlockSubgraph {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "The subgraph node, by its UUID: one holding a graph generator's output, or one placing a stream, whose nodes come back as a copy under new UUIDs."
            )
        )]
        fragment: String,
    },
    /// Place a canvas note on the stream's graph, answering the UUID the runtime makes for it.
    AddNote {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NOTE_TEXT_ARGUMENT_DESCRIPTION))]
        text: String,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NOTE_POSITION_ARGUMENT_DESCRIPTION, with = "[f64; 2]"))]
        position: StudioCanvasPair,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NOTE_SIZE_ARGUMENT_DESCRIPTION, with = "[f64; 2]"))]
        size: StudioCanvasPair,
    },
    /// Set a canvas note's text, position or size.
    SetNoteFields {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NOTE_ARGUMENT_DESCRIPTION))]
        note: String,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NOTE_TEXT_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NOTE_POSITION_ARGUMENT_DESCRIPTION, with = "Option<[f64; 2]>"))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<StudioCanvasPair>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NOTE_SIZE_ARGUMENT_DESCRIPTION, with = "Option<[f64; 2]>"))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<StudioCanvasPair>,
    },
    /// Take a canvas note off the stream's graph.
    RemoveNote {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NOTE_ARGUMENT_DESCRIPTION))]
        note: String,
    },
    /// Take out a labeled group, its nodes left ungrouped.
    RemoveGroup {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GROUP_ARGUMENT_DESCRIPTION))]
        group: String,
    },
    /// Set the value one of a node's inputs holds while no link feeds it, or take it off so the
    /// input reads its declared default.
    SetNodeInputValue {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_NODE_ARGUMENT_DESCRIPTION))]
        node: String,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NODE_INPUT_ARGUMENT_DESCRIPTION))]
        input: String,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NODE_INPUT_MEMBER_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        member: Option<String>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = NODE_INPUT_VALUE_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
    /// Edit what a running node holds inside it, such as moving a prim of a Scene node: the node
    /// makes the edit and answers the new value of the input it keeps it in, which is set as a
    /// `set_node_input_value` is, and kept, undone and saved as one. Refused while the node does
    /// not run, and with the node's own words for an edit it refuses.
    EditNodeContents {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "Leave out, or `[]`: only a node of the stream's own level runs, so only it edits its contents."
            )
        )]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "The running node, by the UUID `graph` lists as its `id`; a node of the stream's own level."
            )
        )]
        node: String,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "What to change, in the terms the node lists its contents in under `graph`'s `components.contents`: for a Scene node, `{\"path\": \"/World/Chair\", \"properties\": {\"translate\": [x, y, z]}}` moves that prim."
            )
        )]
        edit: Map<String, Value>,
    },
    /// Add, take out, duplicate or move one element of a node's pin group, each link and value
    /// of the elements it shifts moving with them, as one step of history.
    EditPinGroup {
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION))]
        stream: Stream,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        level: Vec<Uuid>,
        #[cfg_attr(feature = "mcp-tool-json-schema", schemars(description = GRAPH_EDIT_NODE_ARGUMENT_DESCRIPTION))]
        node: String,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(
                description = "The pin group, by the name `describe_node_types` lists it under, e.g. `layers`."
            )
        )]
        group: String,
        #[cfg_attr(
            feature = "mcp-tool-json-schema",
            schemars(description = "What is done to the group's elements.")
        )]
        edit: PinGroupEdit,
    },
}

/// What an `edit_pin_group` does to a node's pin group, each element by its index from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "mcp-tool-json-schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PinGroupEdit {
    /// One element added after the last, unwired and holding no value.
    Add,
    /// Element `element` taken out with its links and values, each later one moving down one.
    Remove { element: usize },
    /// A copy of element `element` placed after it, holding its values and the links into its
    /// inputs, each later one moving up one.
    Duplicate { element: usize },
    /// Element `element` moved to index `to`, each one between moving one to make room.
    Move { element: usize, to: usize },
}

/// What a set's `member` says, as every tool that takes one says.
pub const NODE_INPUT_MEMBER_ARGUMENT_DESCRIPTION: &str = "The member of a bundle input the value is for, by name: that member alone is set, or taken off with no value, and every other member keeps its value; a member that declares no default is not taken off the saved bundle. Omitted, the value is the whole input's: for a bundle input, each member the object names is set and every other taken off.";

impl<Stream> StreamGraphAction<Stream> {
    /// The path of fragment nodes, from the stream's own level inward, whose inside the action
    /// edits; empty for the stream's own level.
    pub fn level(&self) -> &[Uuid] {
        match self {
            Self::AddNode { level, .. }
            | Self::RemoveNode { level, .. }
            | Self::Connect { level, .. }
            | Self::Disconnect { level, .. }
            | Self::SetNodeInputValue { level, .. }
            | Self::EditNodeContents { level, .. }
            | Self::EditPinGroup { level, .. }
            | Self::RenameNode { level, .. }
            | Self::SetStudioFields { level, .. }
            | Self::AddGroup { level, .. }
            | Self::SetGroupFields { level, .. }
            | Self::RemoveGroup { level, .. }
            | Self::CollapseSelectionIntoSubgraph { level, .. }
            | Self::UnlockSubgraph { level, .. }
            | Self::ImportGraphGenerator { level, .. }
            | Self::UseDependencyStream { level, .. }
            | Self::AddNote { level, .. }
            | Self::SetNoteFields { level, .. }
            | Self::RemoveNote { level, .. } => level,
        }
    }

    /// The same action, its level reached through the placement `placing` first: the action as
    /// the level placing that node sees it.
    pub fn under_the_placement(mut self, placing: Uuid) -> Self {
        self.level_mut().insert(0, placing);
        self
    }

    /// The placement the action's level is reached through first, and the action as the inside
    /// of that placement sees it; `None` for an action at the stream's own level.
    pub fn inside_its_outermost_placement(mut self) -> Option<(Uuid, Self)> {
        let level = self.level_mut();
        if level.is_empty() {
            return None;
        }
        let placing = level.remove(0);
        Some((placing, self))
    }

    fn level_mut(&mut self) -> &mut Vec<Uuid> {
        match self {
            Self::AddNode { level, .. }
            | Self::RemoveNode { level, .. }
            | Self::Connect { level, .. }
            | Self::Disconnect { level, .. }
            | Self::SetNodeInputValue { level, .. }
            | Self::EditNodeContents { level, .. }
            | Self::EditPinGroup { level, .. }
            | Self::RenameNode { level, .. }
            | Self::SetStudioFields { level, .. }
            | Self::AddGroup { level, .. }
            | Self::SetGroupFields { level, .. }
            | Self::RemoveGroup { level, .. }
            | Self::CollapseSelectionIntoSubgraph { level, .. }
            | Self::UnlockSubgraph { level, .. }
            | Self::ImportGraphGenerator { level, .. }
            | Self::UseDependencyStream { level, .. }
            | Self::AddNote { level, .. }
            | Self::SetNoteFields { level, .. }
            | Self::RemoveNote { level, .. } => level,
        }
    }

    /// The stream whose graph the action is to.
    pub fn stream(&self) -> &Stream {
        match self {
            Self::AddNode { stream, .. }
            | Self::RemoveNode { stream, .. }
            | Self::Connect { stream, .. }
            | Self::Disconnect { stream, .. }
            | Self::SetNodeInputValue { stream, .. }
            | Self::EditNodeContents { stream, .. }
            | Self::EditPinGroup { stream, .. }
            | Self::RenameNode { stream, .. }
            | Self::SetStudioFields { stream, .. }
            | Self::ImportGraphGenerator { stream, .. }
            | Self::AddGroup { stream, .. }
            | Self::SetGroupFields { stream, .. }
            | Self::RemoveGroup { stream, .. }
            | Self::UseDependencyStream { stream, .. }
            | Self::CollapseSelectionIntoSubgraph { stream, .. }
            | Self::UnlockSubgraph { stream, .. }
            | Self::AddNote { stream, .. }
            | Self::SetNoteFields { stream, .. }
            | Self::RemoveNote { stream, .. } => stream,
        }
    }

    /// The same action, its stream named as `name_the_stream` names the one it names now.
    pub fn map_stream<Other>(
        self,
        name_the_stream: impl FnOnce(Stream) -> Other,
    ) -> StreamGraphAction<Other> {
        match self {
            Self::AddNode {
                stream,
                level,
                node_type,
                name,
                studio,
                label,
            } => StreamGraphAction::AddNode {
                stream: name_the_stream(stream),
                level,
                node_type,
                name,
                studio,
                label,
            },
            Self::RemoveNode {
                stream,
                level,
                node,
            } => StreamGraphAction::RemoveNode {
                stream: name_the_stream(stream),
                level,
                node,
            },
            Self::Connect {
                stream,
                level,
                source,
                target,
            } => StreamGraphAction::Connect {
                stream: name_the_stream(stream),
                level,
                source,
                target,
            },
            Self::Disconnect {
                stream,
                level,
                source,
                target,
            } => StreamGraphAction::Disconnect {
                stream: name_the_stream(stream),
                level,
                source,
                target,
            },
            Self::RenameNode {
                stream,
                level,
                node,
                name,
            } => StreamGraphAction::RenameNode {
                stream: name_the_stream(stream),
                level,
                node,
                name,
            },
            Self::SetStudioFields {
                stream,
                level,
                node,
                studio,
            } => StreamGraphAction::SetStudioFields {
                stream: name_the_stream(stream),
                level,
                node,
                studio,
            },
            Self::ImportGraphGenerator {
                stream,
                level,
                generator,
                name,
                label,
            } => StreamGraphAction::ImportGraphGenerator {
                stream: name_the_stream(stream),
                level,
                generator,
                name,
                label,
            },
            Self::AddGroup {
                stream,
                level,
                title,
                description,
                color,
                nodes,
            } => StreamGraphAction::AddGroup {
                stream: name_the_stream(stream),
                level,
                title,
                description,
                color,
                nodes,
            },
            Self::SetGroupFields {
                stream,
                level,
                group,
                title,
                description,
                color,
            } => StreamGraphAction::SetGroupFields {
                stream: name_the_stream(stream),
                level,
                group,
                title,
                description,
                color,
            },
            Self::UseDependencyStream {
                stream,
                level,
                project,
                dependency_stream,
                name,
                label,
            } => StreamGraphAction::UseDependencyStream {
                stream: name_the_stream(stream),
                level,
                project,
                dependency_stream,
                name,
                label,
            },
            Self::CollapseSelectionIntoSubgraph {
                stream,
                level,
                nodes,
                name,
                label,
            } => StreamGraphAction::CollapseSelectionIntoSubgraph {
                stream: name_the_stream(stream),
                level,
                nodes,
                name,
                label,
            },
            Self::UnlockSubgraph {
                stream,
                level,
                fragment,
            } => StreamGraphAction::UnlockSubgraph {
                stream: name_the_stream(stream),
                level,
                fragment,
            },
            Self::AddNote {
                stream,
                level,
                text,
                position,
                size,
            } => StreamGraphAction::AddNote {
                stream: name_the_stream(stream),
                level,
                text,
                position,
                size,
            },
            Self::SetNoteFields {
                stream,
                level,
                note,
                text,
                position,
                size,
            } => StreamGraphAction::SetNoteFields {
                stream: name_the_stream(stream),
                level,
                note,
                text,
                position,
                size,
            },
            Self::RemoveNote {
                stream,
                level,
                note,
            } => StreamGraphAction::RemoveNote {
                level,
                stream: name_the_stream(stream),
                note,
            },
            Self::RemoveGroup {
                stream,
                level,
                group,
            } => StreamGraphAction::RemoveGroup {
                stream: name_the_stream(stream),
                level,
                group,
            },
            Self::SetNodeInputValue {
                stream,
                level,
                node,
                input,
                member,
                value,
            } => StreamGraphAction::SetNodeInputValue {
                stream: name_the_stream(stream),
                level,
                node,
                input,
                member,
                value,
            },
            Self::EditNodeContents {
                stream,
                level,
                node,
                edit,
            } => StreamGraphAction::EditNodeContents {
                stream: name_the_stream(stream),
                level,
                node,
                edit,
            },
            Self::EditPinGroup {
                stream,
                level,
                node,
                group,
                edit,
            } => StreamGraphAction::EditPinGroup {
                stream: name_the_stream(stream),
                level,
                node,
                group,
                edit,
            },
        }
    }
}
