// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An edit reads the graph of a project holding a big scene without the scene's prims, which
//! `graph` answers in full and a read of the one node answers on its own.

use super::*;
use crate::core::graph::{GraphNodeWithComponents, NodeContents, StateComponent};
use crate::core::nodes::{NODE_REGISTRY, NodeSpec};
use streamlib_runtime_client_contract::local_api_wire_contract::NodeContentsRowOnTheWire;

/// A node the test has hold a scene.
#[crate::node(execution = manual)]
pub(crate) fn a_node_holding_a_scene() {}

fn a_scene_of(prims: usize) -> NodeContents {
    (0..prims)
        .map(|prim| {
            serde_json::from_value::<NodeContentsRowOnTheWire>(serde_json::json!({
                "path": format!("/World/Street/Block_{prim}"),
                "kind": "Mesh",
                "properties": {
                    "translate": [prim, 0.0, 1.5], "rotate": [0.0, 90.0, 0.0], "scale": [1.0, 1.0, 1.0],
                    "visible": true, "baseColor": [0.2, 0.4, 0.9], "roughness": 0.35,
                },
                "described": {
                    "translate": {"label": "Translate", "kind": "vector"},
                    "rotate": {"label": "Rotate", "kind": "vector"},
                    "scale": {"label": "Scale", "kind": "vector"},
                },
            }))
            .expect("a contents row")
        })
        .collect()
}

/// The graph an edit reads leaves out what each node holds, and the graph the `graph` operation
/// answers carries all of it.
///
/// Mental-revert: rendering both alike, every edit of a project writes out every prim of its scene.
#[test]
#[serial]
fn an_edit_reads_the_graph_without_what_its_nodes_hold() {
    const PRIMS: usize = 32_508;
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<ANodeHoldingAScene::Node>());
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "big-scene");
    let node = project
        .add_node(NodeSpec::new(
            ANodeHoldingAScene::node_class_import_path(),
            serde_json::Value::Null,
        ))
        .expect("the node is added");
    project.compiler.scope_reading(|graph| {
        let node = graph.traversal().v(&node).first().expect("the node");
        node.get::<StateComponent>()
            .expect("its state")
            .clone_inner()
            .note_the_contents_of_the_node(Some(a_scene_of(PRIMS)));
    });

    let began = Instant::now();
    let read_by_an_edit = project.to_json().expect("the graph an edit reads");
    let an_edits = began.elapsed();
    let began = Instant::now();
    let answered = project
        .to_json_with_what_each_node_holds()
        .expect("the graph answered");
    eprintln!(
        "an edit's read {an_edits:?}, the answer's {:?}",
        began.elapsed()
    );

    let components = |graph: &serde_json::Value| graph["nodes"][0]["components"].clone();
    assert!(components(&read_by_an_edit).is_object());
    assert_eq!(components(&read_by_an_edit).get("contents"), None);
    assert_eq!(
        components(&answered)["contents"].as_array().map(Vec::len),
        Some(PRIMS)
    );

    let node_id = || read_by_an_edit["nodes"][0]["id"].as_str().expect("its id");
    let held = project
        .what_a_node_holds(node_id().parse().expect("a UUID"))
        .expect("what the node holds");
    assert_eq!(held.contents.len(), PRIMS);
    let contents_held = components(&read_by_an_edit)["contents_held"].clone();
    assert_eq!(contents_held["rows"], PRIMS);
    assert_eq!(contents_held["revision"].as_str(), held.revision.as_deref());
    assert!(project.what_a_node_holds(uuid::Uuid::new_v4()).is_err());
    runner.shut_down().expect("the engine shuts down");
}
