// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The local API over a real engine loading two projects: each call reaches the
//! project it names, a project not loaded is refused naming the loaded ones,
//! `graph` naming none renders both, and no graph holds a node of the local
//! API's own.

use std::sync::Arc;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

#[cfg(feature = "machine-directories-under-a-test-root")]
use crate::control_plane_stub_support::http_post_over_the_local_api_socket;
use serde_json::{Value, json};
use streamlib::sdk::nodes::{NODE_REGISTRY, NodeSpec};
use streamlib::sdk::runtime::{
    LoadedProjectInThisRuntime, OperationsOnTheProjectsLoadedInThisRuntime,
    OptionsForLoadingOneProject, ProjectLocation, Runner,
};
#[cfg(feature = "machine-directories-under-a-test-root")]
use streamlib_runtime_client_contract::local_api_wire_contract::control_rest_operation_route_path;
#[cfg(feature = "machine-directories-under-a-test-root")]
use streamlib_runtime_client_contract::machine_directories_test_root::TestMachineRoot;
use uuid::Uuid;

use crate::mcp::tests::{first_text_block_json, resource_document, tool_call_result};

/// A native node with nothing to do, added to each comp so each graph has a
/// node of its own to tell it apart.
#[streamlib::sdk::node(execution = manual)]
pub(crate) fn two_projects_test_idle_node() {}

/// An engine with the projects `first` and `second` loaded, each holding one
/// idle node named after its project.
/// The comp asset the comp `first` runs.
const FIRST_COMP_ASSET: Uuid = Uuid::from_u128(0xf1);
/// The comp asset the comp `second` runs.
const SECOND_COMP_ASSET: Uuid = Uuid::from_u128(0x5ec0);

struct AnEngineLoadingTwoProjects {
    engine: Arc<Runner>,
    first: Arc<LoadedProjectInThisRuntime>,
    second: Arc<LoadedProjectInThisRuntime>,
    _project_directories: [tempfile::TempDir; 2],
}

impl AnEngineLoadingTwoProjects {
    fn load() -> Self {
        NODE_REGISTRY.register::<TwoProjectsTestIdleNode::Node>();
        let engine = Runner::new().expect("the engine builds");
        let project_directories = [
            a_temporary_directory_at_owner_only_mode().expect("a project directory"),
            a_temporary_directory_at_owner_only_mode().expect("a project directory"),
        ];
        let [first, second] = [
            ("first", 0, FIRST_COMP_ASSET),
            ("second", 1, SECOND_COMP_ASSET),
        ]
        .map(|(project_id, project, comp_asset)| {
            let loaded_project = engine
                .load_an_empty_project(OptionsForLoadingOneProject::at_project_location(
                    project_id.to_owned(),
                    ProjectLocation {
                        project_directory: project_directories[project].path().to_path_buf(),
                        project: Uuid::new_v4(),
                        comp_asset,
                    },
                ))
                .expect("the project loads");
            let mut idle_node =
                NodeSpec::new(TwoProjectsTestIdleNode::node_class_import_path(), json!({}));
            idle_node.display_name = Some(format!("idle-in-{project_id}"));
            loaded_project
                .add_node_reporting_its_name(idle_node)
                .expect("the idle node is added");
            loaded_project
        });
        Self {
            engine,
            first,
            second,
            _project_directories: project_directories,
        }
    }

    fn operations_on_the_loaded_projects(
        &self,
    ) -> Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime> {
        Arc::clone(&self.engine) as Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>
    }
}

fn node_names_in(graph: &Value) -> Vec<String> {
    graph["nodes"]
        .as_array()
        .expect("a graph lists its nodes")
        .iter()
        .filter_map(|node| node["name"].as_str().map(str::to_string))
        .collect()
}

fn node_types_in(graph: &Value) -> Vec<String> {
    graph["nodes"]
        .as_array()
        .expect("a graph lists its nodes")
        .iter()
        .filter_map(|node| node["type"].as_str().map(str::to_string))
        .collect()
}

fn tool_error_text(tool_result: &Value) -> String {
    crate::mcp::tests::the_refusal_of_a_tool_result(tool_result).runtime_words
}

#[tokio::test(flavor = "multi_thread")]
async fn the_local_api_serves_each_of_two_comps_by_name() {
    let loaded = AnEngineLoadingTwoProjects::load();

    for (project_id, own_node) in [("first", "idle-in-first"), ("second", "idle-in-second")] {
        let graph = first_text_block_json(
            &tool_call_result(
                loaded.operations_on_the_loaded_projects(),
                "graph",
                json!({ "comp": project_id }),
            )
            .await,
        );
        assert_eq!(graph["project_id"], project_id, "{graph}");
        assert_eq!(
            node_names_in(&graph),
            [own_node],
            "the project's own node alone — none of the other project's, and none of the local \
             API's: {graph}"
        );
        assert!(
            node_types_in(&graph)
                .iter()
                .all(|node_type| !node_type.contains("ApiServer")),
            "{graph}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mutation_lands_only_in_the_comp_it_names() {
    let loaded = AnEngineLoadingTwoProjects::load();

    let added = first_text_block_json(
        &tool_call_result(
            loaded.operations_on_the_loaded_projects(),
            "add_node",
            json!({
                "comp": SECOND_COMP_ASSET,
                "type": TwoProjectsTestIdleNode::node_class_import_path().as_str(),
                "name": "added-to-second",
                "mode": "live",
            }),
        )
        .await,
    );

    assert_eq!(added["added_nodes"][0]["name"], "added-to-second");
    assert!(
        node_names_in(&loaded.second.to_json().unwrap()).contains(&"added-to-second".to_string())
    );
    assert!(
        !node_names_in(&loaded.first.to_json().unwrap()).contains(&"added-to-second".to_string()),
        "the project the call did not name is untouched"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_not_loaded_is_refused_naming_the_loaded_ones() {
    let loaded = AnEngineLoadingTwoProjects::load();

    for project_not_loaded in [Uuid::from_u128(0x7d), Uuid::nil()] {
        let refusal = tool_error_text(
            &tool_call_result(
                loaded.operations_on_the_loaded_projects(),
                "remove_node",
                json!({
                    "comp": project_not_loaded,
                    "node": "00000000-0000-4000-8000-000000000000",
                    "mode": "live",
                }),
            )
            .await,
        );

        assert!(
            refusal.contains(&project_not_loaded.to_string()),
            "{refusal}"
        );
        assert!(
            refusal.contains(&FIRST_COMP_ASSET.to_string())
                && refusal.contains(&SECOND_COMP_ASSET.to_string()),
            "{refusal}"
        );
    }
    assert!(
        node_names_in(&loaded.first.to_json().unwrap()).contains(&"idle-in-first".to_string()),
        "a refused call removes nothing"
    );
}

/// `graph` naming no comp renders both under the machine's name; a tool
/// acting on one project that names none is refused naming the argument,
/// however many projects are loaded.
#[tokio::test(flavor = "multi_thread")]
async fn graph_without_a_comp_renders_both_and_a_one_comp_tool_naming_none_is_refused() {
    let loaded = AnEngineLoadingTwoProjects::load();

    let machine_wide = first_text_block_json(
        &tool_call_result(
            loaded.operations_on_the_loaded_projects(),
            "graph",
            json!({}),
        )
        .await,
    );
    assert_eq!(machine_wide["machine"], loaded.engine.machine_name().name());
    let loaded_projects = machine_wide["projects"]
        .as_array()
        .expect("a projects array");
    assert_eq!(
        loaded_projects
            .iter()
            .map(|graph| graph["project_id"].as_str().unwrap_or_default())
            .collect::<Vec<_>>(),
        ["first", "second"],
        "{machine_wide}"
    );
    assert_eq!(node_names_in(&loaded_projects[0]), ["idle-in-first"]);
    assert_eq!(node_names_in(&loaded_projects[1]), ["idle-in-second"]);

    loaded
        .engine
        .unload_project("second")
        .expect("the second project unloads");
    let unnamed = tool_error_text(
        &tool_call_result(
            loaded.operations_on_the_loaded_projects(),
            "remove_node",
            json!({ "node": "00000000-0000-4000-8000-000000000000", "mode": "live" }),
        )
        .await,
    );
    assert!(unnamed.contains("comp"), "{unnamed}");
    assert!(
        node_names_in(&loaded.first.to_json().unwrap()).contains(&"idle-in-first".to_string()),
        "a call naming no project reaches none, even with one loaded"
    );
}

/// `describe_runtime` names the machine `graph` gives every loaded comp's
/// graph under.
#[tokio::test(flavor = "multi_thread")]
async fn describe_runtime_names_the_machine_the_graph_names() {
    let loaded = AnEngineLoadingTwoProjects::load();

    let described = first_text_block_json(
        &tool_call_result(
            loaded.operations_on_the_loaded_projects(),
            "describe_runtime",
            json!({}),
        )
        .await,
    );
    let machine_wide = first_text_block_json(
        &tool_call_result(
            loaded.operations_on_the_loaded_projects(),
            "graph",
            json!({}),
        )
        .await,
    );
    assert_eq!(described["machine"], machine_wide["machine"], "{described}");
    assert_eq!(described["machine"], loaded.engine.machine_name().name());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_graph_resource_renders_every_comp() {
    let loaded = AnEngineLoadingTwoProjects::load();

    let graph = resource_document(
        loaded.operations_on_the_loaded_projects(),
        crate::mcp_resources::LIVE_GRAPH_RESOURCE_URI,
    )
    .await;
    assert_eq!(
        graph["projects"]
            .as_array()
            .expect("a projects array")
            .iter()
            .map(|comp_graph| comp_graph["project_id"].clone())
            .collect::<Vec<_>>(),
        [json!("first"), json!("second")],
        "{graph}"
    );
}

/// The instructions an agent reads before its first call say both ends of a
/// link are in the comp `connect` names, and how a project reads another
/// project's port.
#[test]
fn the_instructions_say_both_ends_of_a_connect_are_in_its_comp_and_name_the_track_receive() {
    let instructions = crate::mcp::LOCAL_API_MCP_SERVER_INSTRUCTIONS;
    for said in [
        "Both ends of a link are ports in the one comp it names",
        "a project reads another project's port at a MoQ relay through a MoqTrackReceive node",
    ] {
        assert!(
            instructions.contains(said),
            "{said:?} not in the instructions"
        );
    }
}

/// The engine's local API is served at `local-api.sock`, the one fixed path
/// in the runtime directory under this run's test machine root, and the socket
/// is gone once the served API drops.
///
/// A test build only: binding `local-api.sock` at the real machine's runtime
/// directory would replace the socket of the runtime running there.
#[cfg(feature = "machine-directories-under-a-test-root")]
#[tokio::test(flavor = "multi_thread")]
async fn the_engines_local_api_is_served_at_the_fixed_socket_path_under_the_test_machine_root() {
    let test_machine_root = TestMachineRoot::from_the_environment()
        .expect("a test build runs under TATOLAB_TEST_MACHINE_ROOT");
    let loaded = AnEngineLoadingTwoProjects::load();
    let runtime_directory = loaded.engine.runtime_directory().path().to_path_buf();
    assert_eq!(runtime_directory, test_machine_root.runtime_directory());
    let local_api_socket_path = runtime_directory.join("local-api.sock");
    assert_eq!(
        loaded.engine.runtime_directory().local_api_socket_path(),
        local_api_socket_path
    );

    let served = crate::serve_the_local_api_for_an_engine(
        &loaded.engine,
        crate::WhereExternalControlsAreKept {
            osc_listening: Some(
                test_machine_root
                    .state_directory()
                    .join("osc-listening.json"),
            ),
            ..Default::default()
        },
    )
    .expect("the local API binds the fixed socket under this run's test machine root");

    let graph_route = control_rest_operation_route_path("graph");
    let (status_line, body) = http_post_over_the_local_api_socket(
        &local_api_socket_path,
        &graph_route,
        r#"{"comp": "second"}"#,
    )
    .await;
    assert!(status_line.contains(" 200 "), "{status_line}");
    assert!(
        body.contains("idle-in-second") && !body.contains("idle-in-first"),
        "{body}"
    );
    let (status_line, body) =
        http_post_over_the_local_api_socket(&local_api_socket_path, &graph_route, "").await;
    assert!(status_line.contains(" 200 "), "{status_line}");
    assert!(
        body.contains("idle-in-first") && body.contains("idle-in-second"),
        "without `project`, every open project: {body}"
    );
    let machine_wide: Value = serde_json::from_str(&body).expect("the graph route answers JSON");
    assert_eq!(
        machine_wide["machine"],
        loaded.engine.describe_this_runtime().machine,
        "the graph route names the machine `describe_runtime` does"
    );
    for params_naming_no_loaded_project in [r#"{"comp": "third"}"#, r#"{"comp": ""}"#] {
        let (status_line, body) = http_post_over_the_local_api_socket(
            &local_api_socket_path,
            &graph_route,
            params_naming_no_loaded_project,
        )
        .await;
        assert!(
            status_line.contains(" 422 "),
            "{params_naming_no_loaded_project}: {status_line}: {body}"
        );
        assert!(
            body.contains("first") && body.contains("second"),
            "{params_naming_no_loaded_project}: {body}"
        );
    }

    drop(served);

    assert!(!local_api_socket_path.exists());
}
