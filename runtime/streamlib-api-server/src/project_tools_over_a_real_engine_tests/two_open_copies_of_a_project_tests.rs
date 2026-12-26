// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project and a copy of it, both open, hold comps of the same UUIDs: an edit naming the comp
//! of one of them changes that one alone, and its UUID by itself is refused.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_naming_the_comp_of_one_of_two_open_copies_changes_that_copy_alone() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    let project_id = engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let comp_asset = project.comp_asset_of("main");
    let copy = a_project_whose_main_comp_holds_one_source();
    let main_comp = std::path::Path::new("comps/main.comp.json");
    std::fs::copy(project.path().join(main_comp), copy.path().join(main_comp))
        .expect("the comp's document is copied as duplicating a project copies it");
    assert_eq!(
        copy.the_graph_document_of("main")["asset"],
        comp_asset.to_string()
    );
    let copy_id =
        engine.a_comp_loaded_from_the_graph_document_of_the_comp_asset(&copy, "main", comp_asset);
    assert_ne!(copy_id, project_id);

    let rename = |comp: String, name: &str| {
        json!({ "comp": comp, "node": SOURCE_NODE_UUID, "name": name,
                "author": an_agent_named("alice") })
    };
    let refusal = engine
        .the_answer_or_the_refusal_of("rename_node", rename(comp_asset.to_string(), "either"))
        .await
        .expect_err("two open projects hold the comp");
    for named in [&project_id, &copy_id] {
        assert!(
            refusal.runtime_words.contains(&format!("`{named}`")),
            "{refusal:?}"
        );
    }
    assert!(
        refusal.runtime_words.contains(&format!("/{comp_asset}`")),
        "{refusal:?}"
    );
    let project_before = project.the_graph_document_of("main");

    engine
        .the_answer_or_the_refusal_of(
            "rename_node",
            rename(format!("{copy_id}/{comp_asset}"), "in-the-copy"),
        )
        .await
        .expect("the copy's comp is named");
    assert_eq!(project.the_graph_document_of("main"), project_before);
    assert_eq!(
        sorted_node_names_in(&copy.the_graph_document_of("main")),
        ["in-the-copy"]
    );
    let copy_edited = copy.the_graph_document_of("main");

    engine
        .the_answer_or_the_refusal_of(
            "rename_node",
            rename(format!("{project_id}/{comp_asset}"), "in-the-project"),
        )
        .await
        .expect("the project's comp is named");
    assert_eq!(copy.the_graph_document_of("main"), copy_edited);
    assert_eq!(
        sorted_node_names_in(&project.the_graph_document_of("main")),
        ["in-the-project"]
    );

    let read = engine
        .the_answer_or_the_refusal_of(
            "graph",
            json!({ "comp": format!("{copy_id}/{comp_asset}") }),
        )
        .await
        .expect("the copy's comp is read");
    assert!(read.to_string().contains("in-the-copy"), "{read}");
    let nowhere = engine
        .the_answer_or_the_refusal_of(
            "rename_node",
            rename(format!("{copy_id}/{}", uuid::Uuid::new_v4()), "nowhere"),
        )
        .await
        .expect_err("the copy holds no such comp");
    assert_eq!(
        nowhere.refusal_code,
        streamlib_runtime_client_contract::local_api_wire_contract::ControlOperationRefusalCode::CompNotFound,
        "{nowhere:?}"
    );
}
