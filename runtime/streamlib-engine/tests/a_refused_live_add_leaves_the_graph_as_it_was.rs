// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An `add_node` applied to a comp's live graph and refused leaves no node behind: the
//! graph a client reads after the refusal is the graph it read before.

use std::sync::Arc;
use std::time::Duration;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

use serial_test::serial;
use streamlib::sdk::nodes::{NODE_REGISTRY, NodeSpec};
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::{LoadedProjectInThisRuntime, Runner, RuntimeOperations};
use streamlib_engine::core::Result;
use streamlib_project_repository::{CompGraphDocumentNode, CompGraphOperation};
use uuid::Uuid;

#[streamlib::sdk::node(execution = manual)]
pub fn refused_live_add_test_node() {}

fn a_project_holding_one_node(
    started: bool,
) -> (
    tempfile::TempDir,
    Arc<Runner>,
    Arc<LoadedProjectInThisRuntime>,
) {
    NODE_REGISTRY.register::<RefusedLiveAddTestNode::Node>();
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = runner
        .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
            project_directory.path(),
            "main",
        ))
        .expect("an empty project loads");
    project
        .add_node(
            NodeSpec::new(
                RefusedLiveAddTestNode::node_class_import_path(),
                serde_json::json!({}),
            )
            .with_display_name("held"),
        )
        .expect("the node is added");
    if started {
        project.start().expect("the project starts");
        project
            .wait_until_every_node_is_running(Duration::from_secs(30))
            .expect("the node runs");
    }
    (project_directory, runner, project)
}

fn add_a_node_live(
    project: &LoadedProjectInThisRuntime,
    node: serde_json::Value,
) -> Result<CompGraphOperation> {
    let node: CompGraphDocumentNode = serde_json::from_value(node).expect("a graph document node");
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a current-thread runtime")
        .block_on(
            project.apply_a_comp_graph_operation_live(CompGraphOperation::AddNode {
                node,
                links: Vec::new(),
            }),
        )
}

fn the_node_names_the_graph_answers(project: &LoadedProjectInThisRuntime) -> Vec<String> {
    let graph = project.to_json().expect("the graph serializes");
    graph["nodes"]
        .as_array()
        .expect("the graph lists its nodes")
        .iter()
        .map(|node| node["name"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
#[serial]
fn an_add_whose_node_the_running_project_cannot_build_leaves_no_node() {
    let (_project_directory, _runner, project) = a_project_holding_one_node(true);
    let before = the_node_names_the_graph_answers(&project);

    let refusal = add_a_node_live(
        &project,
        serde_json::json!({
            "id": Uuid::new_v4(),
            "name": "leak_probe",
            "type": "tatolab.sdk:GraphInput",
            "input_values": {"port": "leak_probe", "pin_type": {"type": "video"}},
        }),
    )
    .expect_err("a GraphInput choosing no pin type is refused")
    .to_string();

    assert!(
        refusal.contains("`GraphInput` node `leak_probe`") && refusal.contains("`pin_type`"),
        "{refusal}"
    );
    assert_eq!(the_node_names_the_graph_answers(&project), before);
    project.stop().expect("the project stops");
}

#[test]
#[serial]
fn an_add_of_a_type_nothing_resolves_leaves_no_node() {
    let (_project_directory, _runner, project) = a_project_holding_one_node(false);
    let before = the_node_names_the_graph_answers(&project);

    add_a_node_live(
        &project,
        serde_json::json!({
            "id": Uuid::new_v4(),
            "name": "ghost",
            "type": "ghost_package::DefinitelyNotARegisteredNode",
        }),
    )
    .expect_err("a type nothing resolves is refused");

    assert_eq!(the_node_names_the_graph_answers(&project), before);
}

#[test]
#[serial]
fn an_add_refused_for_a_uuid_another_node_holds_leaves_that_node() {
    let (_project_directory, _runner, project) = a_project_holding_one_node(false);
    let graph = project.to_json().expect("the graph serializes");
    let held_node_uuid = graph["nodes"][0]["id"].clone();
    let before = the_node_names_the_graph_answers(&project);

    add_a_node_live(
        &project,
        serde_json::json!({
            "id": held_node_uuid,
            "name": "another",
            "type": RefusedLiveAddTestNode::node_class_import_path().as_str(),
        }),
    )
    .expect_err("a UUID the graph's node holds is refused");

    assert_eq!(the_node_names_the_graph_answers(&project), before);
}
