// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A view's options, the settings its manifest declares, are inputs of its node: on a playing
//! stream, an option set live is the value the running view node reads, and one saved is saved
//! on the node and read by it, with no node rebuilt and the stream still running.

use super::input_value_set_tests::the_input_named;
use super::*;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

/// The UUID the graph document gives its `preview`.
const PREVIEW_NODE_UUID: &str = "9e7e9e7e-9e7e-4e7e-8e7e-9e7e9e7e9e7e";

/// A project bringing the view `preview`, whose options are `fit`, a menu of `fit` and
/// `actual_size`, `safe_areas`, a boolean, and `guides`, free-form; its stream `main` holds one
/// node of it.
fn a_project_whose_stream_holds_a_preview() -> ProjectWithGraphDocuments {
    let project = ProjectWithGraphDocuments::holding(json!({
        "stream": "main",
        "nodes": [
            { "id": PREVIEW_NODE_UUID, "name": "preview",
              "type": format!("{TEST_PROJECT_NAME}:preview") },
        ],
        "links": [],
    }));
    let folder = project.path().join("views").join("preview");
    create_directory_and_its_missing_parents_at_the_process_umask(&folder)
        .expect("the view's folder");
    std::fs::write(
        folder.join("tatolab_view.json"),
        json!({
            "contract": "1.1", "view": "3c9b1e52-7a4d-4f18-b6e0-2d8f5a1c9e47", "title": "Preview",
            "entry": "index.html", "placement": "node",
            "inputs": [{ "name": "video", "pin_type": { "type": "texture" } }],
            "settings": { "type": "object", "properties": {
                "fit": { "type": "string", "enum": ["fit", "actual_size"], "default": "fit" },
                "safe_areas": { "type": "boolean", "default": false },
                "guides": { "type": "object", "default": {} },
            } },
        })
        .to_string(),
    )
    .expect("its manifest");
    project
}

/// Mental-revert: a view whose options are no inputs of its node refuses the live set as an
/// input the node does not have, and a saved one never reaches the running node.
#[tokio::test(flavor = "multi_thread")]
async fn a_views_option_set_while_its_stream_plays_reaches_the_running_view_node() {
    let engine = AnEngineRecordingItsStreamsInATemporaryStateDirectory::new();
    let project = a_project_whose_stream_holds_a_preview();
    engine.playing(&project).await;
    let stream_id = project.stream_id_of("main");
    let document_before = project.the_graph_document_of("main");

    let live = engine
        .the_answer_or_the_refusal_of(
            "set_node_input_value",
            json!({ "stream": stream_id, "node": PREVIEW_NODE_UUID, "input": "safe_areas",
                    "value": true, "mode": "live" }),
        )
        .await
        .expect("a playing view node takes its option live");
    assert_eq!(live["mode"], "live", "{live}");
    let preview = the_node_named(&engine.the_live_graph_of(&stream_id), "preview");
    let safe_areas = the_input_named(&preview, "safe_areas");
    assert_eq!(safe_areas["value"], true, "{safe_areas}");
    assert_eq!(safe_areas["value_comes_from"], "live", "{safe_areas}");
    assert_eq!(safe_areas["takes_a_wire"], true, "{safe_areas}");
    let guides = json!({ "thirds": true });
    engine
        .the_answer_or_the_refusal_of(
            "set_node_input_value",
            json!({ "stream": stream_id, "node": PREVIEW_NODE_UUID, "input": "guides",
                    "value": guides, "mode": "live" }),
        )
        .await
        .expect("a playing view node takes its free-form option live");
    let preview = the_node_named(&engine.the_live_graph_of(&stream_id), "preview");
    let guides_input = the_input_named(&preview, "guides");
    assert_eq!(guides_input["value"], guides, "{guides_input}");
    assert_eq!(guides_input["value_comes_from"], "live", "{guides_input}");
    assert_eq!(project.the_graph_document_of("main"), document_before);

    let saved = engine
        .the_answer_or_the_refusal_of(
            "transact",
            json!({ "author": an_agent_named("alice"), "operations": [
                { "operation": "set_node_input_value", "stream": project.stream_asset_of("main"),
                  "node": PREVIEW_NODE_UUID, "input": "fit", "value": "actual_size" },
            ] }),
        )
        .await
        .expect("a playing view node's option is saved");
    assert!(
        saved
            .get("nodes_rebuilt")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty),
        "no node is rebuilt: {saved}"
    );
    let preview = the_node_named(&engine.the_live_graph_of(&stream_id), "preview");
    let fit = the_input_named(&preview, "fit");
    assert_eq!(fit["value"], "actual_size", "{fit}");
    assert_eq!(fit["value_comes_from"], "saved", "{fit}");
    assert_eq!(
        fit["pin_type"],
        json!({ "type": "menu", "option_names": ["fit", "actual_size"] }),
        "{fit}"
    );
    let document = project.the_graph_document_of("main");
    let saved_preview = document["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|node| node["id"] == PREVIEW_NODE_UUID)
        .unwrap_or_else(|| panic!("the document holds the preview: {document}"));
    assert_eq!(
        saved_preview["input_values"]["fit"], "actual_size",
        "{saved_preview}"
    );

    let refusal = engine
        .the_answer_or_the_refusal_of(
            "set_node_input_value",
            json!({ "stream": stream_id, "node": PREVIEW_NODE_UUID, "input": "fit",
                    "value": "stretch", "mode": "live" }),
        )
        .await
        .expect_err("`fit` takes only an option its menu lists");
    assert!(refusal.runtime_words.contains("`fit`"), "{refusal:?}");

    let listing = the_listing_of(&engine.operations_on_the_loaded_streams(), &stream_id).await;
    assert_eq!(listing["state"], "running", "{listing}");
    engine
        .the_project_action_done("close_project", &project)
        .await;
}
