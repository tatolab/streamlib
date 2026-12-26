// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An import's comp placed as a fragment, followed through an update and an undo, and an edit
//! reaching a comp placed at any depth.

use super::*;

impl ProjectWithGraphDocuments {
    /// Add a [`ProjectToolsTestSink`] named `name` to this project's comp `main` as one
    /// committed transaction, answering the commit that records it.
    fn commit_a_sink_named(&self, name: &str) -> String {
        register_the_project_tools_test_sink_once();
        let mut project_repository =
            streamlib_project_repository::ProjectRepository::open(self.path())
                .expect("the project opens");
        project_repository
            .apply_project_operations(
                &streamlib_project_repository::ProjectTransactionAuthor {
                    kind: streamlib_project_repository::ProjectTransactionAuthorKind::Person,
                    name: "arm maintainer".to_owned(),
                    request: None,
                },
                None,
                Vec::new(),
                vec![streamlib_project_repository::ProjectOperation::CompGraph(
                    streamlib_project_repository::GraphOperationOnAComp {
                        comp: self.comp_asset_of("main"),
                        graph_operation:
                            streamlib_project_repository::CompGraphOperation::AddNode {
                                node: streamlib_project_repository::CompGraphDocumentNode {
                                    id: Uuid::new_v4(),
                                    name: name.to_owned(),
                                    node_type: ProjectToolsTestSink::node_class_import_path()
                                        .as_str()
                                        .to_owned(),
                                    input_values: serde_json::Map::new(),
                                    exposed_config_fields: Vec::new(),
                                    studio: Default::default(),
                                    fragment: None,
                                },
                                links: Vec::new(),
                            },
                    },
                )],
                streamlib_project_repository::ProjectTransactionLineage::NewEdit,
            )
            .expect("the sink is committed")
            .into_applied_transaction()
            .commit
    }
}

/// Project `cell` imports project `arm` and places `arm`'s comp as a fragment: the graph
/// document stores the reference alone, the live graph places the comp's nodes under UUIDv5
/// ids, an update over an edited folder waits for its confirmation, the confirmed update and
/// its undo reach the running comp, a fresh load places the import's comp from disk, and
/// the import is removed once no node references it.
#[tokio::test(flavor = "multi_thread")]
async fn an_imported_comp_placed_as_a_fragment_follows_its_folder_through_an_update_and_an_undo() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let arm = a_project_whose_main_comp_holds_one_source();
    arm.commit_a_sink_named("shoulder");
    let shoulder = the_node_named(&arm.the_graph_document_of("main"), "shoulder")["id"]
        .as_str()
        .expect("the arm's shoulder holds a UUID")
        .to_owned();
    let cell = a_project_whose_main_comp_holds_one_source();
    let project_id = engine.a_comp_loaded_from_its_graph_document(&cell, "main");
    let comp_asset = cell.comp_asset_of("main");
    let arm_project = arm.comp_asset_of("main").to_string();
    let call = |tool_name: &'static str, arguments: Value| {
        let operations = engine.operations_on_the_loaded_projects();
        async move { tool_answer(&tool_call_result(operations, tool_name, arguments).await) }
    };

    let added = call(
        "add_dependency",
        json!({ "project_directory": cell.path(), "source": arm.path().display().to_string(),
                "author": an_agent_named("alice") }),
    )
    .await
    .expect("the arm is imported");
    let folder = added["dependency"]["folder"]
        .as_str()
        .expect("add_dependency answers the import's folder")
        .to_owned();
    let import_folder = cell.path().join("imports").join(&folder);
    assert!(
        import_folder.join("comps/main.comp.json").is_file(),
        "{added}"
    );
    let first_version = added["dependency"]["version"].clone();

    let used = call(
        "use_dependency_comp",
        json!({ "comp": comp_asset, "project": arm.project, "dependency_comp": arm_project,
                "name": "arm", "author": an_agent_named("alice") }),
    )
    .await
    .expect("the arm's comp is placed");
    let fragment = used["added_nodes"][0]["node"]
        .as_str()
        .expect("use_dependency_comp answers the fragment node's UUID")
        .to_owned();
    let stored = the_node_named(&cell.the_graph_document_of("main"), "arm");
    assert_eq!(
        stored["input_values"],
        json!({ "comp": { "asset": arm_project, "from": arm.project } }),
        "{stored}"
    );
    assert!(stored.get("fragment").is_none(), "{stored}");
    let live = the_node_named(&engine.the_live_graph_of(&project_id), "arm");
    assert_eq!(
        the_node_names_a_fragment_places(&live),
        ["source", "shoulder"]
    );
    assert_eq!(
        the_node_named(&live["fragment"], "shoulder")["id"],
        json!(the_uuid_a_held_node_takes_under(&fragment, &shoulder)),
        "{live}"
    );
    let placed_again = call(
        "use_dependency_comp",
        json!({ "comp": comp_asset, "project": arm.project, "dependency_comp": arm_project,
                "name": "arm", "author": an_agent_named("alice") }),
    )
    .await
    .expect_err("a name the graph already holds is not placed again");
    assert!(placed_again.contains("already places"), "{placed_again}");

    arm.commit_a_sink_named("elbow");
    let listed = call(
        "list_dependencies",
        json!({ "project_directory": cell.path(), "check_for_newer": true }),
    )
    .await
    .expect("the imports are listed");
    assert_eq!(
        listed["dependencies"][0]["dependency"]["version"], first_version,
        "{listed}"
    );
    assert_eq!(
        listed["dependencies"][0]["newer_version_exists"],
        json!(true),
        "{listed}"
    );
    let refused_while_used = call(
        "remove_dependency",
        json!({ "project_directory": cell.path(), "project": arm.project,
                "author": an_agent_named("alice") }),
    )
    .await
    .expect_err("an import a fragment references is not removed");
    assert!(
        refused_while_used.contains(&fragment),
        "{refused_while_used}"
    );

    std::fs::write(import_folder.join("notes.txt"), "edited in place\n")
        .expect("a file written into the import's folder");
    let waiting = call(
        "update_dependency",
        json!({ "project_directory": cell.path(), "project": arm.project,
                "author": an_agent_named("alice") }),
    )
    .await
    .expect("an update over edited files answers them");
    assert_eq!(
        waiting["overwrite_confirmation_needed"],
        json!(true),
        "{waiting}"
    );
    assert_eq!(waiting["edited_files"], json!(["notes.txt"]), "{waiting}");
    assert!(waiting.get("commit").is_none(), "{waiting}");
    assert_eq!(
        the_node_names_a_fragment_places(&the_node_named(
            &engine.the_live_graph_of(&project_id),
            "arm"
        )),
        ["source", "shoulder"]
    );

    let updated = call(
        "update_dependency",
        json!({ "project_directory": cell.path(), "project": arm.project,
                "overwrite_edited_files": true, "author": an_agent_named("alice") }),
    )
    .await
    .expect("the import is copied again");
    assert_ne!(updated["dependency"]["version"], first_version, "{updated}");
    assert!(!import_folder.join("notes.txt").exists());
    assert_eq!(
        the_node_names_a_fragment_places(&the_node_named(
            &engine.the_live_graph_of(&project_id),
            "arm"
        )),
        ["source", "shoulder", "elbow"]
    );
    assert!(
        the_node_named(&cell.the_graph_document_of("main"), "arm")
            .get("fragment")
            .is_none()
    );

    call(
        "undo",
        json!({ "project_directory": cell.path(), "author": an_agent_named("alice") }),
    )
    .await
    .expect("the update is undone");
    assert_eq!(
        the_node_names_a_fragment_places(&the_node_named(
            &engine.the_live_graph_of(&project_id),
            "arm"
        )),
        ["source", "shoulder"]
    );
    let restarted = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let reloaded_project_id = restarted.a_comp_loaded_from_its_graph_document(&cell, "main");
    let reloaded = the_node_named(&restarted.the_live_graph_of(&reloaded_project_id), "arm");
    assert_eq!(
        the_node_names_a_fragment_places(&reloaded),
        ["source", "shoulder"]
    );

    call(
        "remove_node",
        json!({ "comp": comp_asset, "node": fragment, "author": an_agent_named("alice") }),
    )
    .await
    .expect("the fragment is taken out");
    let removed = call(
        "remove_dependency",
        json!({ "project_directory": cell.path(), "project": arm.project,
                "author": an_agent_named("alice") }),
    )
    .await
    .expect("an import no node references any longer is removed");
    assert_eq!(removed["dependency"]["folder"], json!(folder), "{removed}");
    assert!(!import_folder.exists());
    let listed_after = call(
        "list_dependencies",
        json!({ "project_directory": cell.path() }),
    )
    .await
    .expect("the imports are listed");
    assert_eq!(listed_after["dependencies"], json!([]), "{listed_after}");
}

/// The graph of the comp `comp_name` holding one fragment named after each comp of
/// `held_comp_names`, each a reference to `project`'s own project.
fn the_graph_of_a_comp_holding_fragments_of(
    project: &ProjectWithGraphDocuments,
    comp_name: &str,
    held_comp_names: &[&str],
) -> Value {
    let fragment_nodes: Vec<Value> = held_comp_names
        .iter()
        .map(|held_comp_name| {
            json!({
                "id": Uuid::new_v4(),
                "name": held_comp_name,
                "type": COMP_NODE_TYPE,
                "input_values": {
                    "comp": { "asset": project.comp_asset_of(held_comp_name) }
                },
            })
        })
        .collect();
    json!({ "comp": comp_name, "nodes": fragment_nodes, "links": [] })
}

/// `left` holds `main` and `top` holds `left`, so the open project places `top` alone at its top
/// level. An edit to `main` reaches the fragment of it in `left` and, through `left`, in `top`,
/// while their graph documents keep the references alone; its undo reaches both again.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_to_a_project_reaches_each_loaded_project_holding_it_at_any_depth() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let cell = a_project_whose_main_comp_holds_one_source();
    cell.write_the_graph_document(the_graph_of_a_comp_holding_fragments_of(
        &cell,
        "left",
        &["main"],
    ));
    cell.write_the_graph_document(the_graph_of_a_comp_holding_fragments_of(
        &cell,
        "top",
        &["left"],
    ));
    let project_id = engine.a_comp_loaded_from_its_graph_document(&cell, "top");
    let main_asset = cell.comp_asset_of("main");
    let main_in_top = |engine: &AnEngineRecordingItsProjectsInATemporaryStateDirectory| {
        let left_in_top = the_node_named(
            &engine.the_live_graph_of_the_comp(&project_id, "top"),
            "left",
        );
        the_node_names_a_fragment_places(&the_node_named(&left_in_top["fragment"], "main"))
    };
    assert_eq!(main_in_top(&engine), ["source"]);

    let sink_type = ProjectToolsTestSink::node_class_import_path();
    tool_answer(
        &tool_call_result(
            engine.operations_on_the_loaded_projects(),
            "add_node",
            json!({ "comp": main_asset, "type": sink_type.as_str(), "name": "wrist",
                    "author": an_agent_named("alice") }),
        )
        .await,
    )
    .expect("main is edited");

    assert_eq!(main_in_top(&engine), ["source", "wrist"]);
    assert!(
        the_node_named(&cell.the_graph_document_of("left"), "main")
            .get("fragment")
            .is_none()
    );

    tool_answer(
        &tool_call_result(
            engine.operations_on_the_loaded_projects(),
            "undo",
            json!({ "project_directory": cell.path(), "author": an_agent_named("alice") }),
        )
        .await,
    )
    .expect("the edit is undone");
    assert_eq!(main_in_top(&engine), ["source"]);
}

/// `left` holds `main`; placing `left` in `main` would make each hold the other, so the edit is
/// refused naming both comps, and `main` is left as it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_comp_fragment_that_would_close_a_cycle_is_refused_naming_each_comp() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let cell = a_project_whose_main_comp_holds_one_source();
    cell.write_the_graph_document(the_graph_of_a_comp_holding_fragments_of(
        &cell,
        "left",
        &["main"],
    ));
    let project_id = engine.a_comp_loaded_from_its_graph_document(&cell, "left");
    let main_asset = cell.comp_asset_of("main");

    let refusal = tool_answer(
        &tool_call_result(
            engine.operations_on_the_loaded_projects(),
            "transact",
            json!({ "operations": [
                { "operation": "add_node", "comp": main_asset, "type": COMP_NODE_TYPE,
                  "name": "left", "as": "left" },
                { "operation": "set_node_input_value", "comp": main_asset, "node": "left",
                  "input": "comp", "value": { "asset": cell.comp_asset_of("left") } },
            ], "author": an_agent_named("alice") }),
        )
        .await,
    )
    .expect_err("a fragment closing a cycle is refused");

    assert!(
        refusal.contains("cycle") && refusal.contains("`main`") && refusal.contains("`left`"),
        "{refusal}"
    );
    assert_eq!(
        the_node_names_a_fragment_places(&the_node_named(
            &engine.the_live_graph_of_the_comp(&project_id, "left"),
            "main"
        )),
        ["source"]
    );
}

/// An open project places `look` at its top level until an edit places it in `main`, when it
/// runs only there; undoing the placement places `look` at the project's top level again.
#[tokio::test(flavor = "multi_thread")]
async fn a_comp_an_edit_places_runs_only_where_it_is_placed_until_the_edit_is_undone() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let operations_on_the_loaded_projects = &engine.operations_on_the_loaded_projects();
    let project = a_project_whose_main_comp_holds_one_source();
    let mut look = the_graph_of_a_comp_named("look");
    look["nodes"][0]["id"] = json!(Uuid::new_v4());
    project.write_the_graph_document(look);
    let project_id = engine.a_project_opened_by_its_run(&project).await;
    assert_eq!(
        engine.the_comps_the_running_project_places(&project_id),
        ["look", "main"],
        "look runs at the project's top level while nothing places it"
    );

    tool_answer(
        &tool_call_result(
            Arc::clone(operations_on_the_loaded_projects),
            "transact",
            json!({ "operations": [
                { "operation": "add_node", "comp": project.comp_asset_of("main"),
                  "type": COMP_NODE_TYPE, "name": "look", "as": "look" },
                { "operation": "set_node_input_value", "comp": project.comp_asset_of("main"),
                  "node": "look", "input": "comp",
                  "value": { "asset": project.comp_asset_of("look") } },
            ], "author": an_agent_named("alice") }),
        )
        .await,
    )
    .expect("main places look");
    assert_eq!(
        engine.the_comps_the_running_project_places(&project_id),
        ["main"],
        "look runs only where main places it"
    );
    assert_eq!(
        operations_on_the_loaded_projects.ids_of_the_loaded_projects(),
        [project_id.as_str()]
    );

    tool_answer(
        &tool_call_result(
            Arc::clone(operations_on_the_loaded_projects),
            "undo",
            json!({ "project_directory": project.path(), "author": an_agent_named("alice") }),
        )
        .await,
    )
    .expect("the undo applies");
    assert_eq!(
        engine.the_comps_the_running_project_places(&project_id),
        ["look", "main"],
        "look runs at the project's top level again once nothing places it"
    );
}
