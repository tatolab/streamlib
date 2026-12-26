// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Every graph edit names its comp by the comp asset's UUID: an edit records one action, under
//! that UUID, whose undo works once the project is loaded again; and a comp id the runtime
//! holds nothing under is refused with `comp_not_found`, naming what it holds.

use super::*;

/// The answer of the graph edit `tool_name` sent `arguments` by alice, failing the test on a
/// refusal.
async fn the_edit_applied(
    engine: &AnEngineRecordingItsProjectsInATemporaryStateDirectory,
    tool_name: &str,
    mut arguments: Value,
) -> Value {
    arguments["author"] = an_agent_named("alice");
    engine
        .the_answer_or_the_refusal_of(tool_name, arguments)
        .await
        .unwrap_or_else(|refusal| panic!("{tool_name} is refused: {refusal:?}"))
}

/// The actions history records in its newest `count` transactions, oldest first.
fn the_actions_recorded_oldest_first(
    project: &ProjectWithGraphDocuments,
    count: usize,
) -> Vec<Value> {
    streamlib_project_repository::ProjectRepository::open(project.path())
        .expect("the project opens")
        .applied_transactions_newest_first(count)
        .expect("history reads")
        .into_iter()
        .rev()
        .map(|applied| serde_json::to_value(&applied.transaction.actions).unwrap())
        .collect()
}

/// Each graph edit naming a comp by its asset's UUID applies to that comp inside the open
/// project: a node added and linked, renamed, moved, set, grouped, noted, unlinked and taken out,
/// each alone and inside `transact`, answered and recorded under the comp asset's UUID.
#[tokio::test(flavor = "multi_thread")]
async fn every_graph_edit_takes_the_comp_by_its_asset() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    let project_id = engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let comp_asset = project.comp_asset_of("main");
    let sink_type = ProjectToolsTestSink::node_class_import_path();

    let added = the_edit_applied(
        &engine,
        "add_node",
        json!({ "comp": comp_asset, "type": sink_type.as_str(), "name": "monitor" }),
    )
    .await;
    assert_eq!(
        added["added_nodes"][0]["project_id"],
        comp_asset.to_string(),
        "{added}"
    );
    let monitor = added["added_nodes"][0]["node"]
        .as_str()
        .expect("add_node answers the node's UUID")
        .to_owned();
    super::input_value_set_tests::register_the_input_value_test_node_once();
    let mixed = the_edit_applied(
        &engine,
        "add_node",
        json!({ "comp": comp_asset, "name": "mixer",
                "type": super::input_value_test_node::InputValueTestNode::node_class_import_path().as_str() }),
    )
    .await;
    let mixer = mixed["added_nodes"][0]["node"].as_str().unwrap().to_owned();
    the_edit_applied(
        &engine,
        "set_node_input_value",
        json!({ "comp": comp_asset, "node": mixer, "input": "frame_width", "value": 640 }),
    )
    .await;
    the_edit_applied(
        &engine,
        "set_node_input_value",
        json!({ "comp": comp_asset, "node": mixer, "input": "gain", "value": 0.25 }),
    )
    .await;
    let link = json!({ "comp": comp_asset,
                       "source": { "node": SOURCE_NODE_UUID, "port": "video" },
                       "target": { "node": monitor, "port": "video" } });
    let connected = the_edit_applied(&engine, "connect", link.clone()).await;
    assert_eq!(
        connected["connected_links"][0]["project_id"],
        comp_asset.to_string()
    );
    the_edit_applied(
        &engine,
        "rename_node",
        json!({ "comp": comp_asset, "node": SOURCE_NODE_UUID, "name": "camera" }),
    )
    .await;
    the_edit_applied(
        &engine,
        "set_studio_fields",
        json!({ "comp": comp_asset, "node": SOURCE_NODE_UUID,
                "studio": { "position": [120, 40] } }),
    )
    .await;
    let grouped = the_edit_applied(
        &engine,
        "add_group",
        json!({ "comp": comp_asset, "title": "sources", "nodes": [SOURCE_NODE_UUID] }),
    )
    .await;
    let group = grouped["added_groups"][0]["group"].as_str().unwrap();
    the_edit_applied(
        &engine,
        "set_group_fields",
        json!({ "comp": comp_asset, "group": group, "title": "cameras" }),
    )
    .await;
    the_edit_applied(
        &engine,
        "remove_group",
        json!({ "comp": comp_asset, "group": group }),
    )
    .await;
    let noted = the_edit_applied(
        &engine,
        "add_note",
        json!({ "comp": comp_asset, "text": "check the exposure",
                "position": [40, 300], "size": [240, 120] }),
    )
    .await;
    let note = noted["added_notes"][0]["note"].as_str().unwrap();
    the_edit_applied(
        &engine,
        "set_note_fields",
        json!({ "comp": comp_asset, "note": note, "text": "check the focus" }),
    )
    .await;
    the_edit_applied(
        &engine,
        "remove_note",
        json!({ "comp": comp_asset, "note": note }),
    )
    .await;
    the_edit_applied(&engine, "disconnect", link).await;
    the_edit_applied(
        &engine,
        "remove_node",
        json!({ "comp": comp_asset, "node": monitor }),
    )
    .await;
    let transacted = the_edit_applied(
        &engine,
        "transact",
        json!({ "operations": [
            { "operation": "add_node", "comp": comp_asset, "type": sink_type.as_str(),
              "name": "spare", "as": "spare" },
            { "operation": "connect", "comp": comp_asset,
              "source": { "node": SOURCE_NODE_UUID, "port": "video" },
              "target": { "node": "spare", "port": "video" } },
        ] }),
    )
    .await;
    assert_eq!(
        transacted["added_nodes"][0]["project_id"],
        comp_asset.to_string()
    );

    let kept = project.the_graph_document_of("main");
    assert_eq!(
        sorted_node_names_in(&kept),
        ["camera", "mixer", "spare"],
        "{kept}"
    );
    assert_eq!(
        links_by_node_name_in(&kept),
        ["camera/video -> spare/video"]
    );
    assert_eq!(
        super::input_value_set_tests::the_input_values_of(&kept, &mixer),
        json!({ "frame_width": 640, "gain": 0.25 })
    );
    let live = engine.the_live_graph_of(&project_id);
    assert_eq!(
        sorted_node_names_in(&live),
        ["camera", "mixer", "spare"],
        "{live}"
    );
    // Every edit above commits once.
    let recorded = the_actions_recorded_oldest_first(&project, 64);
    assert_eq!(recorded.len(), 16, "{recorded:?}");
    let actions: Vec<Value> = recorded
        .iter()
        .flat_map(|actions| actions.as_array().cloned().unwrap_or_default())
        .collect();
    assert_eq!(actions.len(), 17, "{actions:?}");
    for action in &actions {
        assert_eq!(action["comp"], comp_asset.to_string(), "{action}");
    }
}

/// An `add_node` sent twice to a comp records the same action both times, and the undo of the
/// second, made by a runtime that loaded the project again, takes the node out.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_sent_twice_records_the_same_action_and_undoes_after_a_reload() {
    let project = a_project_whose_main_comp_holds_one_source();
    let comp_asset = project.comp_asset_of("main");
    let sink_type = ProjectToolsTestSink::node_class_import_path();
    let add_the_monitor = |loaded_project: Value| json!({ "comp": loaded_project, "type": sink_type.as_str(), "name": "monitor" });
    {
        let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
        let _ = engine.a_comp_loaded_from_its_graph_document(&project, "main");
        the_edit_applied(&engine, "add_node", add_the_monitor(json!(comp_asset))).await;
        the_edit_applied(
            &engine,
            "undo",
            json!({ "project_directory": project.path() }),
        )
        .await;
        the_edit_applied(&engine, "add_node", add_the_monitor(json!(comp_asset))).await;
    }
    let recorded = the_actions_recorded_oldest_first(&project, 3);
    assert_eq!(recorded.len(), 3, "{recorded:?}");
    assert_eq!(recorded[0], recorded[2], "{recorded:?}");
    assert_eq!(recorded[2][0]["comp"], comp_asset.to_string());

    let reloaded = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let reloaded_project_id = reloaded.a_comp_loaded_from_its_graph_document(&project, "main");
    assert_eq!(
        sorted_node_names_in(&reloaded.the_live_graph_of(&reloaded_project_id)),
        ["monitor", "source"]
    );
    the_edit_applied(
        &reloaded,
        "undo",
        json!({ "project_directory": project.path() }),
    )
    .await;
    assert_eq!(
        sorted_node_names_in(&project.the_graph_document_of("main")),
        ["source"]
    );
    assert_eq!(
        sorted_node_names_in(&reloaded.the_live_graph_of(&reloaded_project_id)),
        ["source"]
    );
}

/// A project id the runtime holds no project under is refused with `comp_not_found`, at the
/// operation that names it, in words naming the projects the runtime holds; nothing is saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_id_no_comp_is_held_under_is_refused_naming_the_comps_held() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    let project_id = engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let saved_before = project.the_graph_document_of("main");

    let refusal = engine
        .the_answer_or_the_refusal_of(
            "transact",
            json!({ "author": an_agent_named("alice"), "operations": [
                { "operation": "rename_node", "comp": project_id,
                  "node": SOURCE_NODE_UUID, "name": "camera" },
                { "operation": "rename_node", "comp": "nowhere-0a1b2c",
                  "node": SOURCE_NODE_UUID, "name": "lens" },
            ] }),
        )
        .await
        .expect_err("a project id no project is held under is refused");
    assert_eq!(
        refusal.refusal_code,
        streamlib_runtime_client_contract::local_api_wire_contract::ControlOperationRefusalCode::CompNotFound,
        "{refusal:?}"
    );
    assert_eq!(refusal.refused_operation_index, Some(1), "{refusal:?}");
    assert!(
        refusal.runtime_words.contains("`nowhere-0a1b2c`")
            && refusal.runtime_words.contains(&format!("`{project_id}`")),
        "{refusal:?}"
    );
    assert_eq!(project.the_graph_document_of("main"), saved_before);
}

/// A transact refused for a comp id no comp is held under, beside one naming a comp by its
/// asset, and an edit naming the comp refused for a blank idempotency key, are each kept on the
/// project's change feed with the operations as they were sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_edit_naming_its_comp_is_kept_on_the_change_feed() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    let _ = engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let comp_asset = project.comp_asset_of("main");
    let served = LocalApiServedOnAFreshSocket::over(engine.operations_on_the_loaded_projects());
    let connection = rmcp_client_over_the_upgraded_stream(&served).await;
    let transactions_resource_uri = tool_answer(
        &tool_call_over_the_connection(
            &connection,
            "list_assets",
            json!({ "project_directory": project.path() }),
        )
        .await,
    )
    .expect("the project's assets list")["transactions_resource_uri"]
        .as_str()
        .expect("the change feed's URI")
        .to_owned();

    let operations_by_id = json!([
        { "operation": "rename_node", "comp": comp_asset,
          "node": SOURCE_NODE_UUID, "name": "camera" },
        { "operation": "rename_node", "comp": "nowhere-0a1b2c",
          "node": SOURCE_NODE_UUID, "name": "lens" },
    ]);
    let refused_by_id = tool_call_over_the_connection(
        &connection,
        "transact",
        json!({ "operations": operations_by_id, "author": an_agent_named("alice") }),
    )
    .await;
    assert_eq!(refused_by_id["isError"], true, "{refused_by_id}");
    let refused_for_its_key = tool_call_over_the_connection(
        &connection,
        "rename_node",
        json!({ "comp": comp_asset, "node": SOURCE_NODE_UUID, "name": "camera",
                "author": an_agent_named("bob"), "idempotency_key": "" }),
    )
    .await;
    assert_eq!(
        refused_for_its_key["isError"], true,
        "{refused_for_its_key}"
    );

    let read = connection
        .read_resource(rmcp::model::ReadResourceRequestParams::new(
            transactions_resource_uri,
        ))
        .await
        .expect("the change feed reads");
    let read = serde_json::to_value(read).unwrap();
    let feed: Value = serde_json::from_str(read["contents"][0]["text"].as_str().unwrap()).unwrap();
    let entries = feed["transactions"].as_array().expect("the feed's entries");
    let (newest, refused_before_it) = (&entries[0], &entries[1]);
    assert_eq!(newest["status"], "refused", "{feed}");
    assert_eq!(newest["author_name"], "bob", "{feed}");
    assert_eq!(
        newest["operations"],
        json!([{ "operation": "rename_node", "comp": comp_asset,
                 "node": SOURCE_NODE_UUID, "name": "camera" }])
    );
    assert_eq!(refused_before_it["status"], "refused", "{feed}");
    assert_eq!(refused_before_it["author_name"], "alice", "{feed}");
    assert_eq!(refused_before_it["operations"], operations_by_id);
    assert_eq!(
        refused_before_it["refusal"]["refusal_code"],
        "comp_not_found"
    );
}

/// A contents edit naming its comp by the comp's asset is asked of the node it names, not
/// refused for where the node is. Fail-without-fix: it is refused as inside a placed comp.
#[tokio::test(flavor = "multi_thread")]
async fn a_contents_edit_naming_the_comp_by_its_asset_is_asked_of_its_node() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    engine.a_comp_loaded_from_its_graph_document(&project, "main");

    let refusal = engine
        .the_answer_or_the_refusal_of(
            "transact",
            json!({ "operations": [{
                        "operation": "edit_node_contents",
                        "comp": project.comp_asset_of("main"),
                        "node": SOURCE_NODE_UUID,
                        "edit": { "path": "/World/Chair",
                                  "properties": { "translate": [1, 2, 3] } },
                    }],
                    "author": an_agent_named("alice") }),
        )
        .await
        .expect_err("a source holds no contents to edit");

    let refusal = format!("{refusal:?}");
    assert!(refusal.contains("edits"), "{refusal}");
    assert!(!refusal.contains("placed comp"), "{refusal}");
}

/// Two contents edits of one node through two placements of its comp, in one transaction, are
/// refused before the node is asked, and so is an edit whose level does not hold the node it
/// names. Fail-without-fix: the node is asked, and refuses as one with no contents.
#[tokio::test(flavor = "multi_thread")]
async fn a_contents_edit_is_refused_before_its_node_is_asked_when_it_would_undo_another() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let comp_asset = project.comp_asset_of("main");
    let sink = engine.a_sink_linked_from_the_source_of_main(&project).await;
    let placing = engine
        .a_node_of_main_collapsed_into_sub(&project, &sink)
        .await;
    let placed = super::collapsed_selection_and_placed_comp_tests::the_comp_asset_placed_by(
        &project.the_graph_document_of("main"),
        &placing,
    );
    let again = the_edit_applied(
        &engine,
        "transact",
        json!({ "operations": [
            { "operation": "add_node", "comp": comp_asset, "as": "again",
              "type": COMP_NODE_TYPE, "name": "sub-again" },
            { "operation": "set_node_input_value", "comp": comp_asset,
              "node": "again", "input": "comp", "value": { "asset": placed } },
        ] }),
    )
    .await;
    let placing_again = again["added_nodes"][0]["node"].as_str().unwrap().to_owned();
    let the_edit_at = |level: &str, node: &str| {
        json!({ "operation": "edit_node_contents", "comp": comp_asset, "level": [level],
                "node": node, "edit": { "path": "/World/Chair" } })
    };
    let drawn_in = |level: &str| the_uuid_a_held_node_takes_under(level, &sink);

    let through_both = engine
        .the_answer_or_the_refusal_of(
            "transact",
            json!({ "operations": [the_edit_at(&placing, &drawn_in(&placing)),
                                   the_edit_at(&placing_again, &drawn_in(&placing_again))],
                    "author": an_agent_named("alice") }),
        )
        .await
        .expect_err("the second edit would undo the first");
    let at_another_level = engine
        .the_answer_or_the_refusal_of(
            "transact",
            json!({ "operations": [the_edit_at(&placing, &drawn_in(&placing_again))],
                    "author": an_agent_named("alice") }),
        )
        .await
        .expect_err("the level holds no such node");

    let through_both = format!("{through_both:?}");
    assert!(
        through_both.contains("cannot follow another operation on that node"),
        "{through_both}"
    );
    let at_another_level = format!("{at_another_level:?}");
    assert!(
        at_another_level.contains("NodeNotFound"),
        "{at_another_level}"
    );
}
