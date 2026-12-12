// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

use serial_test::serial;
use streamlib::sdk::nodes::{NODE_REGISTRY, NodeSpec};
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::{LoadedProjectInThisRuntime, Runner, RuntimeOperations};
use streamlib_engine::core::Result;
use streamlib_project_repository::CompGraphOperation;
use uuid::Uuid;

#[streamlib::sdk::node(
    execution = manual,
    input("frame_width", pin_type = Integer, takes_a_value = true),
)]
pub fn frame_width_taking_test_node() {}

fn a_running_project_with_a_frame_width_taking_node() -> (
    tempfile::TempDir,
    Arc<Runner>,
    Arc<LoadedProjectInThisRuntime>,
    Uuid,
) {
    NODE_REGISTRY.register::<FrameWidthTakingTestNode::Node>();
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = runner
        .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
            project_directory.path(),
            "main",
        ))
        .expect("an empty project loads");
    let node_uuid = Uuid::new_v4();
    project
        .add_node(
            NodeSpec::new(
                FrameWidthTakingTestNode::node_class_import_path(),
                serde_json::json!({"frame_width": 640}),
            )
            .with_node_uuid(node_uuid),
        )
        .expect("the node is added");
    project.start().expect("the project starts");
    project
        .wait_until_every_node_is_running(Duration::from_secs(30))
        .expect("the node runs");
    (project_directory, runner, project, node_uuid)
}

fn set_the_node_config_live(
    project: &LoadedProjectInThisRuntime,
    node: Uuid,
    to: serde_json::Value,
) -> Result<CompGraphOperation> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a current-thread runtime")
        .block_on(
            project.apply_a_comp_graph_operation_live(CompGraphOperation::SetNodeConfig {
                node,
                from: serde_json::json!({"frame_width": 640}),
                to,
            }),
        )
}

fn the_config_the_graph_answers_for(
    project: &LoadedProjectInThisRuntime,
    node: Uuid,
) -> serde_json::Value {
    let graph = project.to_json().expect("the graph serializes");
    graph["nodes"]
        .as_array()
        .and_then(|nodes| {
            nodes
                .iter()
                .find(|rendered| rendered["id"] == node.to_string())
        })
        .map(|rendered| rendered["input_values"].clone())
        .expect("the graph holds the node")
}

#[test]
#[serial]
fn the_graph_answers_a_config_the_running_node_took_as_soon_as_the_edit_answers() {
    let (_project_directory, _runner, project, node) =
        a_running_project_with_a_frame_width_taking_node();

    set_the_node_config_live(&project, node, serde_json::json!({"frame_width": 1280}))
        .expect("the running node takes the width");

    assert_eq!(
        the_config_the_graph_answers_for(&project, node),
        serde_json::json!({"frame_width": 1280})
    );
    project.stop().expect("the project stops");
}

#[test]
#[serial]
fn a_config_the_type_of_its_input_refuses_is_refused_and_the_node_keeps_its_config() {
    let (_project_directory, _runner, project, node) =
        a_running_project_with_a_frame_width_taking_node();

    let refusal =
        set_the_node_config_live(&project, node, serde_json::json!({"frame_width": "wide"}))
            .expect_err("a width the type of the input refuses is refused")
            .to_string();

    assert!(refusal.contains("`frame_width`"), "{refusal}");
    assert_eq!(
        the_config_the_graph_answers_for(&project, node),
        serde_json::json!({"frame_width": 640})
    );
    project.stop().expect("the project stops");
}
