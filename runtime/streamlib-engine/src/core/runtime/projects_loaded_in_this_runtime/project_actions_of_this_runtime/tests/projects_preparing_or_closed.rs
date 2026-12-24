// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project that is preparing or closed: its comps held from their documents alone, and the
//! node catalog it lists with none of its node code read.

use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use super::*;
use crate::core::descriptors::NodeDescriptor;
use streamlib_project_repository::{PROJECT_VIEWS_DIRECTORY, TATOLAB_VIEW_MANIFEST_FILE_NAME};
use crate::core::runtime::projects_loaded_in_this_runtime::operations_on_the_projects_loaded_in_this_runtime::OperationsOnTheProjectsLoadedInThisRuntime;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

#[test]
#[serial]
fn a_comp_whose_project_is_preparing_is_held_from_its_document_alone_and_loads_the_document_as_edited()
 {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    let (stub_uv, gate) = a_uv_making_the_venv_once_released(&project);
    stub_uv.handed_to(&runner);
    let queued = runner
        .open_project(project_open_or_reload_request_of(project.path()))
        .expect("an open of a project is queued");
    the_project_action_once(&runner, &queued.action_id, |action| {
        action.step == Some(ProjectLifecycleActionStep::MakingTheVenv)
    });

    let loaded_projects = runner
        .the_projects_to_read_or_edit(std::slice::from_ref(&camera))
        .expect("a project preparing is held from its document alone");
    let graph = loaded_projects
        .runtime_operations_of(&camera)
        .and_then(|held_alone| held_alone.to_json())
        .expect("the graph held from its document renders");
    assert_eq!(graph["nodes"].as_array().map(Vec::len), Some(1), "{graph}");
    assert!(
        runner
            .loaded_project_of_the_id_when_loaded(&camera)
            .is_none(),
        "a project held alone is never entered in the project table"
    );
    drop(loaded_projects);

    let mut edited = the_graph_of_a_comp_named("camera");
    edited["nodes"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "second_source",
            "type": MockOutputOnlyNode::Node::node_class_import_path().as_str(),
        }));
    project.write_the_graph_document(edited);
    std::fs::write(&gate, "").unwrap();
    let done = the_project_action_once_finished(&runner, &queued.action_id);

    assert_eq!(done.state, ProjectLifecycleActionState::Done, "{done:?}");
    assert_eq!(
        runner
            .loaded_project_of_the_id(&camera)
            .unwrap()
            .node_count(),
        2,
        "the load reads the document as it was edited while the project prepared"
    );
}

#[test]
#[serial]
fn a_load_waits_for_an_edit_made_through_a_comp_held_from_its_document() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    let (stub_uv, gate) = a_uv_making_the_venv_once_released(&project);
    stub_uv.handed_to(&runner);
    let queued = runner
        .open_project(project_open_or_reload_request_of(project.path()))
        .expect("an open of a project is queued");
    the_project_action_once(&runner, &queued.action_id, |action| {
        action.step == Some(ProjectLifecycleActionStep::MakingTheVenv)
    });

    let projects_being_edited = runner
        .the_projects_to_read_or_edit(std::slice::from_ref(&camera))
        .expect("a project preparing is held from its document alone");
    std::fs::write(&gate, "").unwrap();
    the_project_action_once(&runner, &queued.action_id, |action| {
        action.step == Some(ProjectLifecycleActionStep::Starting)
    });
    let mut edited = the_graph_of_a_comp_named("camera");
    edited["nodes"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "second_source",
            "type": MockOutputOnlyNode::Node::node_class_import_path().as_str(),
        }));
    project.write_the_graph_document(edited);
    drop(projects_being_edited);
    let done = the_project_action_once_finished(&runner, &queued.action_id);

    assert_eq!(done.state, ProjectLifecycleActionState::Done, "{done:?}");
    assert_eq!(
        runner
            .loaded_project_of_the_id(&camera)
            .unwrap()
            .node_count(),
        2,
        "the load reads the document only once the edit made through the comp held from it \
         is written"
    );
}

#[test]
#[serial]
fn a_graph_document_given_another_documents_node_uuid_while_its_project_prepares_refuses_the_load()
{
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let (stub_uv, gate) = a_uv_making_the_venv_once_released(&project);
    stub_uv.handed_to(&runner);
    let queued = runner
        .open_project(project_open_or_reload_request_of(project.path()))
        .expect("an open of a project is queued");
    the_project_action_once(&runner, &queued.action_id, |action| {
        action.step == Some(ProjectLifecycleActionStep::MakingTheVenv)
    });

    let camera_document: serde_json::Value =
        serde_json::from_slice(&std::fs::read(project.graph_document_path_of("camera")).unwrap())
            .unwrap();
    let mut copied_by_hand = the_graph_of_a_comp_named("camera-copy");
    copied_by_hand["nodes"][0]["id"] = camera_document["nodes"][0]["id"].clone();
    project.write_the_graph_document(copied_by_hand);
    std::fs::write(&gate, "").unwrap();
    the_project_action_once_finished(&runner, &queued.action_id);

    // The project fails as one, naming both comps' documents.
    let failed_because = the_record_of(state_directory.path(), &project.project_id_of("camera"))
        .failed_because
        .unwrap_or_default();
    assert!(
        failed_because.contains("`comps/camera.comp.json`")
            && failed_because.contains("`comps/camera-copy.comp.json`"),
        "{failed_because}"
    );
}

#[test]
#[serial]
fn a_comp_of_a_closed_project_is_held_from_its_document_alone() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let queued = runner
        .close_project(project.path())
        .expect("a close of an open project is queued");
    the_project_action_once_finished(&runner, &queued.action_id);

    let loaded_projects = runner
        .the_projects_to_read_or_edit(std::slice::from_ref(&camera))
        .expect("a project of a closed project is held from its document alone");
    let graph = loaded_projects
        .runtime_operations_of(&camera)
        .and_then(|held_alone| held_alone.to_json())
        .expect("the graph held from its document renders");

    assert_eq!(graph["nodes"].as_array().map(Vec::len), Some(1), "{graph}");
    drop(loaded_projects);
    assert!(runner.ids_of_the_loaded_projects().is_empty());
    assert_eq!(
        runner.list_open_projects()[0].state,
        OpenProjectListingState::Closed
    );
}

#[test]
#[serial]
fn the_node_catalog_of_a_comp_of_a_closed_project_lists_the_native_types_reading_none_of_its_node_code()
 {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let meter_view_folder = project
        .project_directory
        .join(PROJECT_VIEWS_DIRECTORY)
        .join("meter");
    create_directory_and_its_missing_parents_at_the_process_umask(&meter_view_folder).unwrap();
    std::fs::write(
        meter_view_folder.join(TATOLAB_VIEW_MANIFEST_FILE_NAME),
        serde_json::to_vec(&serde_json::json!({
            "contract": "1.0", "title": "Meter", "entry": "index.html", "placement": "node",
        }))
        .unwrap(),
    )
    .unwrap();
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let catalog_while_loaded = runner
        .node_catalog_of_the_comp_a_call_names(&camera)
        .expect("a loaded project's catalog answers");
    let queued = runner
        .close_project(project.path())
        .expect("a close of an open project is queued");
    the_project_action_once_finished(&runner, &queued.action_id);

    let catalog_while_closed = runner
        .node_catalog_of_the_comp_a_call_names(&camera)
        .expect("a project of a closed project still answers its node catalog");

    let types_of = |catalog: &[NodeDescriptor]| -> BTreeSet<String> {
        catalog
            .iter()
            .map(|descriptor| descriptor.node_class_import_path.as_str().to_owned())
            .collect()
    };
    let types_while_closed = types_of(&catalog_while_closed);
    assert!(
        types_while_closed.contains(MockOutputOnlyNode::Node::node_class_import_path().as_str()),
        "the native type of the project's node is listed"
    );
    assert!(
        types_while_closed.contains(&format!("{}:meter", project.project)),
        "the view the comp's project brings is listed"
    );
    // Other tests may register native types meanwhile, so the catalog read later holds at least
    // every type of the one read while the project was loaded.
    assert!(
        types_of(&catalog_while_loaded).is_subset(&types_while_closed),
        "the closed project lists every type it listed while loaded"
    );
    assert!(
        runner.ids_of_the_loaded_projects().is_empty(),
        "reading the catalog leaves the project unloaded"
    );
    assert_eq!(
        runner.list_open_projects()[0].state,
        OpenProjectListingState::Closed
    );
}

#[test]
#[serial]
fn the_node_catalog_of_a_project_this_runtime_does_not_hold_is_refused_naming_it() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    let refusal = runner
        .node_catalog_of_the_comp_a_call_names("nowhere")
        .expect_err("a project this runtime does not hold is refused");

    assert!(matches!(refusal, Error::NotFound(_)), "{refusal}");
    assert!(
        refusal
            .to_string()
            .contains("no project with the id `nowhere`"),
        "{refusal}"
    );
}

#[test]
#[serial]
fn a_comp_this_runtime_does_not_list_is_not_held_from_any_document() {
    let runner = a_runner_recording_its_projects_in(Some(
        a_temporary_directory_at_owner_only_mode().unwrap().path(),
    ));

    let refusal = runner
        .the_projects_to_read_or_edit(&["nowhere".to_owned()])
        .err()
        .expect("a project not listed is refused");

    assert!(matches!(refusal, Error::NotFound(_)), "{refusal}");
}
