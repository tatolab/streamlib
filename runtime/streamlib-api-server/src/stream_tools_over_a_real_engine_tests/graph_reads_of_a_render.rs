// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Reading a project's graph as `graph` renders it: its comps lifted into one level, a node
//! and what a fragment places found by name, and a document held against the running graph.

use super::*;

/// `render`, an open project's graph as `graph` renders it, with the nodes and links of each
/// comp its root places lifted to its own level in place of the nodes placing them; any other
/// render as it is.
pub(super) fn each_comp_of_a_project_render_lifted_into_one_level(mut render: Value) -> Value {
    if render["project_root"] != true {
        return render;
    }
    let (mut nodes, mut links, mut groups) = (Vec::new(), Vec::new(), Vec::new());
    let mut studio = Value::Null;
    let mut references = Vec::new();
    for placing in render["nodes"].as_array().into_iter().flatten() {
        let running_under = format!("{}-", placing["name"].as_str().unwrap_or_default());
        for reference in render["references"].as_array().into_iter().flatten() {
            if let (Some(node), Some(referenced)) = (
                reference["node"]
                    .as_str()
                    .and_then(|node| node.strip_prefix(&running_under)),
                reference["referenced_node"]
                    .as_str()
                    .and_then(|node| node.strip_prefix(&running_under)),
            ) {
                references.push(json!({ "node": node, "referenced_node": referenced }));
            }
        }
        groups.extend(
            placing["fragment"]["groups"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        );
        if studio.is_null() {
            studio = placing["fragment"]["studio"].clone();
        }
        nodes.extend(
            placing["fragment"]["nodes"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        );
        links.extend(
            placing["fragment"]["links"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        );
    }
    render["nodes"] = Value::Array(nodes);
    render["links"] = Value::Array(links);
    if let Some(render) = render.as_object_mut() {
        render.remove("project_root");
        render.remove("references");
        if !references.is_empty() {
            render.insert("references".to_owned(), Value::Array(references));
        }
        if !groups.is_empty() {
            render.insert("groups".to_owned(), Value::Array(groups));
        }
        if !studio.is_null() {
            render.insert("studio".to_owned(), studio);
        }
    }
    render
}

/// The node named `name` of the graph document or render `graph`.
pub(super) fn the_node_named(graph: &Value, name: &str) -> Value {
    let graph = &each_comp_of_a_project_render_lifted_into_one_level(graph.clone());
    graph["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|node| node["name"] == name)
        .cloned()
        .unwrap_or_else(|| panic!("the graph holds no node `{name}`: {graph}"))
}

/// The UUID of the node named `name` in `graph`.
pub(super) fn the_uuid_of_the_node_named(graph: &Value, name: &str) -> String {
    the_node_named(graph, name)["id"]
        .as_str()
        .expect("the node holds a UUID")
        .to_string()
}

/// The names of the nodes the fragment of `fragment_node` places, in order.
pub(super) fn the_node_names_a_fragment_places(fragment_node: &Value) -> Vec<String> {
    fragment_node["fragment"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|node| node["name"].as_str().map(str::to_owned))
        .collect()
}

/// The UUID a node of a held stream takes in the fragment `fragment_node` places it under.
pub(super) fn the_uuid_a_held_node_takes_under(fragment_node: &str, held_node: &str) -> String {
    Uuid::new_v5(
        &Uuid::parse_str(fragment_node).expect("the fragment node's UUID"),
        Uuid::parse_str(held_node)
            .expect("the held node's UUID")
            .as_bytes(),
    )
    .to_string()
}

/// The graph of the stream `main` holding one node with its UUID, as the runtime writes it.
pub(super) fn the_graph_of_main_with_a_node_uuid() -> Value {
    let mut graph = the_graph_of_a_stream_named("main");
    graph["nodes"][0]["id"] = json!(Uuid::new_v4());
    graph
}

/// The mixer of a project's `main`, collapsed into the placed stream `sub`, beside a
/// `GraphInput` `volume` added inside `sub`: the placing node's UUID, and the mixer's and
/// `volume`'s UUIDs as `main` draws them inside it.
pub(super) struct TheMixerInsideAPlacedStream {
    pub(super) subgraph: String,
    pub(super) mixer: String,
    pub(super) volume: String,
}

impl AnEngineRecordingItsStreamsInATemporaryStateDirectory {
    /// The mixer of `project`'s loaded `main` collapsed by `alice` into the placed stream
    /// `sub`, with a `GraphInput` `volume` added beside it inside `sub`.
    pub(super) async fn the_mixer_collapsed_into_a_placed_stream(
        &self,
        project: &ProjectWithGraphDocuments,
    ) -> TheMixerInsideAPlacedStream {
        let stream_asset = project.stream_asset_of("main");
        let collapsed = self
            .the_answer_or_the_refusal_of(
                "collapse_selection_into_subgraph",
                json!({ "comp": stream_asset, "nodes": [input_value_set_tests::MIXER_NODE_UUID], "name": "sub",
                        "author": an_agent_named("alice") }),
            )
            .await
            .expect("the mixer collapses into `sub`");
        let subgraph = collapsed["added_nodes"][0]["node"]
            .as_str()
            .expect("the placing node")
            .to_owned();
        let set_on_volume = |input: &str, value: Value| {
            json!({ "operation": "set_node_input_value", "comp": stream_asset,
                    "level": [subgraph], "node": "volume", "input": input, "value": value })
        };
        self.the_answer_or_the_refusal_of(
            "transact",
            json!({ "operations": [
                { "operation": "add_node", "comp": stream_asset, "level": [subgraph],
                  "type": streamlib_project_repository::GRAPH_INPUT_NODE_TYPE,
                  "name": "volume", "as": "volume" },
                set_on_volume("port", json!("volume")),
                set_on_volume("pin_type", json!({ "type": "float" })),
            ], "author": an_agent_named("alice") }),
        )
        .await
        .expect("a `GraphInput` is added inside `sub`");
        let sub = project.the_graph_document_of("sub");
        let drawn = |name: &str| {
            the_uuid_a_held_node_takes_under(
                &subgraph,
                the_node_named(&sub, name)["id"]
                    .as_str()
                    .expect("the node's UUID"),
            )
        };
        TheMixerInsideAPlacedStream {
            mixer: drawn("mixer"),
            volume: drawn("volume"),
            subgraph,
        }
    }
}

/// Assert `graph_document`, a stream's graph document, holds what `running`, its live graph
/// render, runs: the same nodes by UUID, each with its name, type and saved input values, the
/// same links, and no input running a live value the document does not hold.
pub(super) fn assert_the_graph_document_equals_the_running_graph(
    graph_document: &Value,
    running: &Value,
) {
    let live_inputs: Vec<String> = the_entries_held_in(running, "nodes")
        .flat_map(|node| {
            node["ports"]["inputs"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|input| {
                    std::iter::once(input).chain(input["members"].as_array().into_iter().flatten())
                })
                .filter(|input| input["value_comes_from"] == "live")
                .map(move |input| format!("{}: {input}", node["name"]))
        })
        .collect();
    assert_eq!(
        live_inputs,
        Vec::<String>::new(),
        "inputs run live values the document does not hold"
    );
    assert_eq!(
        the_nodes_and_links_held_in(graph_document),
        the_nodes_and_links_held_in(running),
        "the graph document and the running graph"
    );
}

/// The nodes `graph` holds, by UUID, each with its name, type and saved input values, and its
/// links, each end by its node's UUID; `graph` is a graph document or a live graph render, a
/// document's link naming its node by UUID or by name.
pub(super) fn the_nodes_and_links_held_in(graph: &Value) -> Value {
    let nodes: Vec<&Value> = the_entries_held_in(graph, "nodes").collect();
    let uuid_of = |node: &Value| -> Value {
        nodes
            .iter()
            .find(|held| held["id"] == *node || held["name"] == *node)
            .map(|held| held["id"].clone())
            .unwrap_or_else(|| panic!("a link names a node `{node}` the graph does not hold"))
    };
    let mut held_nodes: Vec<Value> = nodes
        .iter()
        .map(|node| {
            let input_values = match &node["input_values"] {
                Value::Null => json!({}),
                input_values => input_values.clone(),
            };
            json!({ "id": node["id"], "name": node["name"], "type": node["type"],
                    "input_values": input_values })
        })
        .collect();
    held_nodes.sort_by_cached_key(|node| node["id"].to_string());
    let end_of = |end: &Value| json!({ "node": uuid_of(&end["node"]), "port": end["port"], "member": end["member"] });
    let mut held_links: Vec<Value> = the_entries_held_in(graph, "links")
        .map(|link| json!({ "source": end_of(&link["source"]), "target": end_of(&link["target"]) }))
        .collect();
    held_links.sort_by_cached_key(Value::to_string);
    json!({ "nodes": held_nodes, "links": held_links })
}
