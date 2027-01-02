// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a node holds inside it is left out of a graph asked for without it, which says how much
//! it holds and of which report, and is read on its own.

use super::*;
use streamlib_runtime_client_contract::local_api_wire_contract::NodeContentsRowOnTheWire;

/// A native source that holds a chair, as a Scene node holds its prims.
#[streamlib::sdk::node(execution = continuous(interval_ms = 5), output("video", pin_type = Texture, formats = ["rgba8_unorm"]))]
fn project_tools_test_source_holding_a_chair()
-> impl FnMut(&streamlib::sdk::context::RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        ctx.report_contents(Some(vec![NodeContentsRowOnTheWire {
            path: "/World/Chair".to_owned(),
            kind: "Mesh".to_owned(),
            properties: serde_json::Map::new(),
            wired: Default::default(),
            described: Default::default(),
            also_shows: None,
        }]));
        Ok(())
    }
}

/// A client that asks for the graph without contents is told a node inside a comp holds one row,
/// reads that row by the node's id, and is given the same revision by both; a client that does
/// not ask is answered the rows in the graph.
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — a project's start creates the engine's GPU context; run with --features hardware-tests"
)]
async fn the_contents_of_a_node_are_read_apart_from_a_graph_asked_for_without_them() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<ProjectToolsTestSourceHoldingAChair::Node>());
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(json!({
        "comp": "room",
        "nodes": [{
            "id": SOURCE_NODE_UUID,
            "name": "source",
            "type": ProjectToolsTestSourceHoldingAChair::node_class_import_path().as_str(),
        }],
        "links": [],
    }));
    let operations_on_the_loaded_projects = engine.operations_on_the_loaded_projects();
    let opened =
        the_run_of_the_project_once_finished(&operations_on_the_loaded_projects, project.path())
            .await;
    assert_eq!(opened["projects"][0]["state"], "running", "{opened}");
    let project_id = project.project_id_of("room");
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        Arc::clone(&operations_on_the_loaded_projects),
    )
    .await;

    let short_node = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let graph = served
                .control_call(
                    "graph",
                    json!({ "comp": project_id, "without_contents": true }),
                )
                .await;
            let node = graph["result"]["nodes"][0]["fragment"]["nodes"][0].clone();
            if node["components"]["contents_held"].is_object() {
                break node;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the node reports the chair");
    assert_eq!(short_node["components"].get("contents"), None);
    assert_eq!(short_node["components"]["contents_held"]["rows"], 1);

    let held = served
        .control_call(
            "read_node_contents",
            json!({ "project_id": project_id, "node": short_node["id"] }),
        )
        .await;
    assert_eq!(held["result"]["contents"][0]["path"], "/World/Chair");
    assert_eq!(
        held["result"]["revision"],
        short_node["components"]["contents_held"]["revision"]
    );

    let full = served
        .control_call("graph", json!({ "comp": project_id }))
        .await;
    assert_eq!(
        full["result"]["nodes"][0]["fragment"]["nodes"][0]["components"]["contents"],
        held["result"]["contents"]
    );

    let refused = served
        .control_call(
            "read_node_contents",
            json!({ "project_id": project_id, "node": Uuid::new_v4() }),
        )
        .await;
    assert!(refused["error"].is_object(), "{refused}");
}
