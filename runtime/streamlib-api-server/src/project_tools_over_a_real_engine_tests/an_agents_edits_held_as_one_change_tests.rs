// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An agent's edits for one request, on a project that runs: listed as one change, one value
//! put back, the whole undone in one step, accepted, and left out of a duplicate.

use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

use super::input_value_set_tests::{
    MIXER_NODE_UUID, a_project_whose_main_comp_holds_a_mixer, the_input_values_of,
};
use super::*;

const REQUEST: &str = "8a4d1c7e-louder";

fn the_agent_asked_to_make_it_louder() -> Value {
    json!({
        "kind": "agent",
        "name": "alice",
        "request": { "id": REQUEST, "text": "Make it louder, and watch it" },
    })
}

fn a_person() -> Value {
    json!({ "kind": "person", "name": "Dana" })
}

/// A second monitor added, then `gain` set twice, each as a tool call of its own.
async fn make_it_louder(
    engine: &AnEngineRecordingItsProjectsInATemporaryStateDirectory,
    comp_asset: &str,
) {
    engine
        .the_answer_or_the_refusal_of(
            "add_node",
            json!({ "comp": comp_asset, "name": "second-monitor",
                    "type": ProjectToolsTestSink::node_class_import_path().as_str(),
                    "author": the_agent_asked_to_make_it_louder() }),
        )
        .await
        .expect("the node is added");
    for gain in [0.5, 0.75] {
        engine
            .the_answer_or_the_refusal_of(
                "set_node_input_value",
                json!({ "comp": comp_asset, "node": MIXER_NODE_UUID, "input": "gain",
                        "value": gain, "author": the_agent_asked_to_make_it_louder() }),
            )
            .await
            .expect("the value is set");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_s_edits_are_one_change_put_back_in_part_and_undone_in_one_step() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_a_mixer();
    let project_id = engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let comp_asset = project.comp_asset_of("main").to_string();
    make_it_louder(&engine, &comp_asset).await;

    let list = json!({ "project_directory": project.path() });
    let listed = engine
        .the_answer_or_the_refusal_of("list_pending_changes", list.clone())
        .await
        .expect("the changes are listed");
    let changes = listed["changes"].as_array().expect("a list of changes");
    assert_eq!(changes.len(), 1, "{listed}");
    let change = &changes[0];
    assert_eq!(change["change"], REQUEST, "{change}");
    assert_eq!(
        change["request_text"], "Make it louder, and watch it",
        "{change}"
    );
    assert_eq!(change["transactions"].as_array().map(Vec::len), Some(3));
    assert_eq!(change["nodes_added"][0]["name"], "second-monitor");
    assert_eq!(
        change["values_changed"],
        json!([{ "comp": comp_asset, "node": MIXER_NODE_UUID, "input": "gain",
                 "old_value": null, "new_value": 0.75, "value_now": 0.75 }])
    );

    engine
        .the_answer_or_the_refusal_of(
            "put_back_change_values",
            json!({ "project_directory": project.path(), "change": REQUEST, "author": a_person(),
                    "values": [{ "comp": comp_asset, "node": MIXER_NODE_UUID, "input": "gain" }] }),
        )
        .await
        .expect("the value is put back");
    let kept = project.the_graph_document_of("main");
    assert_eq!(the_input_values_of(&kept, MIXER_NODE_UUID), json!({}));
    assert_eq!(
        sorted_node_names_in(&engine.the_live_graph_of(&project_id)),
        ["mixer", "monitor", "second-monitor"]
    );

    let undone = engine
        .the_answer_or_the_refusal_of(
            "undo_change",
            json!({ "project_directory": project.path(), "change": REQUEST,
                    "author": a_person() }),
        )
        .await
        .expect("the change is undone");
    assert_eq!(undone["takes_back"], change["transactions"], "{undone}");
    assert_eq!(undone["author_name"], "Dana", "{undone}");
    assert_eq!(
        sorted_node_names_in(&engine.the_live_graph_of(&project_id)),
        ["mixer", "monitor"]
    );
    assert_eq!(
        sorted_node_names_in(&project.the_graph_document_of("main")),
        ["mixer", "monitor"]
    );
    let listed = engine
        .the_answer_or_the_refusal_of("list_pending_changes", list)
        .await
        .expect("the changes are listed");
    assert_eq!(listed["changes"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_project_is_duplicated_as_it_was_before_a_change_and_the_change_accepted() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_a_mixer();
    engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let comp_asset = project.comp_asset_of("main").to_string();
    make_it_louder(&engine, &comp_asset).await;
    let beside = a_temporary_directory_at_owner_only_mode().expect("a folder beside the project");
    let into = beside.path().join("before");

    let duplicate = engine
        .the_answer_or_the_refusal_of(
            "duplicate_project_before_change",
            json!({ "project_directory": project.path(), "change": REQUEST, "into": into,
                    "author": a_person() }),
        )
        .await
        .expect("the project is duplicated");
    assert!(
        duplicate["project_name"]
            .as_str()
            .is_some_and(|name| name.ends_with(" before")),
        "{duplicate}"
    );
    let before: Value = serde_json::from_slice(
        &std::fs::read(into.join("comps/main.comp.json")).expect("the duplicate's comp"),
    )
    .expect("a graph document");
    assert_ne!(
        before["asset"].as_str(),
        Some(comp_asset.as_str()),
        "an edit naming the project's comp would reach the duplicate too"
    );
    assert_eq!(sorted_node_names_in(&before), ["mixer", "monitor"]);
    assert_eq!(the_input_values_of(&before, MIXER_NODE_UUID), json!({}));
    assert_eq!(
        sorted_node_names_in(&project.the_graph_document_of("main")),
        ["mixer", "monitor", "second-monitor"]
    );

    let accept = json!({ "project_directory": project.path(), "change": REQUEST,
                         "author": a_person() });
    let accepted = engine
        .the_answer_or_the_refusal_of("accept_change", accept.clone())
        .await
        .expect("the change is accepted");
    assert_eq!(accepted["accepts_change"], REQUEST, "{accepted}");
    assert_eq!(accepted["operations"], json!([]), "{accepted}");
    let refused = engine
        .the_answer_or_the_refusal_of("accept_change", accept)
        .await
        .expect_err("it is pending no more");
    assert!(
        refused.runtime_words.contains("holds no pending change"),
        "{}",
        refused.runtime_words
    );
}
