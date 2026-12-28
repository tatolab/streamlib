// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib_project_repository::the_runtime_version_the_project_was_last_updated_with;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

#[test]
#[serial]
fn a_run_in_a_project_with_no_venv_makes_it_with_the_runtime_unit_uv_then_compiles() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let stub_uv = StubRuntimeUnitUv::making_the_venv_moved_aside_from(&project);
    stub_uv.handed_to(&runner);

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();

    the_one_running_project_of(&run);
    assert_eq!(stub_uv.runs(), ["sync"]);
    assert!(project.interpreter().is_file());
}

#[test]
#[serial]
fn making_a_projects_venv_current_syncs_it_with_the_runtime_unit_uv_and_loads_no_project() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let stub_uv = StubRuntimeUnitUv::making_the_venv_moved_aside_from(&project);
    stub_uv.handed_to(&runner);

    let queued = runner
        .make_the_projects_venv_current(project.path())
        .unwrap();

    let done = the_project_action_once_finished(&runner, &queued.action_id);
    assert_eq!(done.state, ProjectLifecycleActionState::Done, "{done:?}");
    assert_eq!(done.kind, ProjectLifecycleActionKind::MakeTheVenvCurrent);
    assert!(done.comps.is_empty(), "{:?}", done.comps);
    assert_eq!(stub_uv.runs(), ["sync"]);
    assert!(project.interpreter().is_file());
    assert!(runner.list_open_projects().is_empty());
}

#[test]
#[serial]
fn a_projects_comps_keep_their_listed_state_while_its_venv_is_made_current() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let (stub_uv, gate) = a_uv_making_the_venv_once_released(&project);
    stub_uv.handed_to(&runner);
    std::fs::write(&gate, "").unwrap();
    let opened = runner
        .open_project(project_open_or_reload_request_of(project.path()))
        .unwrap();
    the_project_action_once_finished(&runner, &opened.action_id);
    let the_listed_states = |runner: &Runner| {
        runner
            .list_open_projects()
            .into_iter()
            .map(|listing| {
                (
                    listing.project_id,
                    listing.state,
                    listing.failed_because,
                    listing.project_action_under_way,
                )
            })
            .collect::<Vec<_>>()
    };
    let listed_before_the_sync = the_listed_states(&runner);
    assert!(!listed_before_the_sync.is_empty());
    std::fs::remove_file(&gate).unwrap();
    std::fs::write(
        project.path().join("pyproject.toml"),
        "[project]\nname = \"camera\"\ndependencies = [\"pyserial\"]\n",
    )
    .unwrap();

    let queued = runner
        .make_the_projects_venv_current(project.path())
        .unwrap();
    the_project_action_once(&runner, &queued.action_id, |action| {
        action.step == Some(ProjectLifecycleActionStep::MakingTheVenv)
    });

    assert_eq!(the_listed_states(&runner), listed_before_the_sync);
    std::fs::write(&gate, "").unwrap();
    let done = the_project_action_once_finished(&runner, &queued.action_id);
    assert_eq!(done.state, ProjectLifecycleActionState::Done, "{done:?}");
    assert_eq!(stub_uv.runs().len(), 2, "{:?}", stub_uv.runs());
}

#[test]
#[serial]
fn making_a_projects_venv_current_fails_in_uvs_words_when_its_sync_fails() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    let stub_uv = StubRuntimeUnitUv::failing_writing(UV_RESOLUTION_FAILURE);
    stub_uv.handed_to(&runner);

    let queued = runner
        .make_the_projects_venv_current(project.path())
        .unwrap();

    let failed = the_project_action_once_finished(&runner, &queued.action_id);
    assert_eq!(
        failed.state,
        ProjectLifecycleActionState::Failed,
        "{failed:?}"
    );
    assert!(
        failed
            .failed_because
            .as_deref()
            .is_some_and(|why| why.contains(UV_RESOLUTION_FAILURE)),
        "{failed:?}"
    );
}

#[test]
fn making_the_venv_current_of_a_project_not_named_by_its_absolute_path_is_refused() {
    let runner = a_runner_recording_its_projects_in(None);

    let refused = runner
        .make_the_projects_venv_current(Path::new("relative/project"))
        .unwrap_err();

    assert!(refused.to_string().contains("absolute"), "{refused}");
}

#[test]
#[serial]
fn a_run_whose_venv_interpreter_runs_never_runs_uv() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let stub_uv = StubRuntimeUnitUv::failing_writing(UV_RESOLUTION_FAILURE);
    stub_uv.handed_to(&runner);

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();

    the_one_running_project_of(&run);
    assert!(stub_uv.runs().is_empty(), "{:?}", stub_uv.runs());
}

#[cfg(unix)]
#[test]
#[serial]
fn a_run_whose_venv_interpreter_does_not_run_has_its_venv_made_again() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let stub_uv = StubRuntimeUnitUv::making_the_venv_moved_aside_from(&project);
    stub_uv.handed_to(&runner);
    owner_only_directory::create_an_owner_only_directory_and_its_missing_parents(
        &project.path().join(".venv").join("bin"),
    )
    .unwrap();
    std::os::unix::fs::symlink("/nonexistent/python3.12", project.interpreter()).unwrap();

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();

    the_one_running_project_of(&run);
    assert_eq!(stub_uv.runs(), ["sync"]);
}

#[test]
#[serial]
fn a_run_whose_venv_uv_cannot_make_holds_each_comp_from_its_document_failed_in_uvs_words() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("camera"));
    let stub_uv = StubRuntimeUnitUv::failing_writing(UV_RESOLUTION_FAILURE);
    stub_uv.handed_to(&runner);

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();

    let (loaded_project, failed_because) = the_one_failed_project_of(&run);
    assert!(
        failed_because.contains(UV_RESOLUTION_FAILURE),
        "{failed_because}"
    );
    assert_eq!(
        loaded_project.project_location,
        project.location_of("camera")
    );
    assert!(
        !project.path().join(".venv").exists(),
        "the half-made venv was left"
    );
    let held = runner
        .loaded_project_of_the_id(&loaded_project.project_id)
        .unwrap();
    assert!(held.is_held_from_its_document() && held.runtime_context.lock().is_none());
    let listed = runner
        .list_open_projects()
        .into_iter()
        .find(|listed| listed.project_id == loaded_project.project_id)
        .unwrap();
    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert_eq!(listed.failed_because.as_deref(), Some(failed_because));
    assert_eq!(
        the_record_of(state_directory.path(), &loaded_project.project_id).failed_because,
        Some(failed_because.to_string())
    );
}

#[test]
#[serial]
fn a_project_naming_python_node_types_whose_venv_uv_cannot_make_is_listed_failed_in_uvs_words() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    project.write_the_graph_document(the_graph_of_a_comp_naming_a_type_not_described("camera"));
    let stub_uv = StubRuntimeUnitUv::failing_writing(UV_RESOLUTION_FAILURE);
    stub_uv.handed_to(&runner);

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();

    let (loaded_project, failed_because) = the_one_failed_project_of(&run);
    assert!(
        failed_because.contains(UV_RESOLUTION_FAILURE),
        "{failed_because}"
    );
    let listed = runner
        .list_open_projects()
        .into_iter()
        .find(|listed| listed.project_id == loaded_project.project_id)
        .unwrap();
    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert_eq!(listed.failed_because.as_deref(), Some(failed_because));
    assert!(
        listed
            .condition
            .diagnostics
            .first()
            .is_some_and(|diagnostic| diagnostic.words.contains(UV_RESOLUTION_FAILURE)),
        "{listed:?}"
    );
}

#[test]
#[serial]
fn a_run_whose_venv_uv_cannot_make_writes_uvs_lines_to_the_projects_log_under_no_project() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    let stub_uv = StubRuntimeUnitUv::failing_writing(UV_RESOLUTION_FAILURE);
    stub_uv.handed_to(&runner);

    runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();

    let page = streamlib_runtime_client_contract::project_log_records::project_log_records_after(
        &resolve_every_link_in(project.path()).unwrap(),
        None,
        None,
        None,
        4096,
    )
    .expect("the project's log reads");
    let uv_line = page
        .records
        .iter()
        .find(|record| {
            record["message"]
                .as_str()
                .is_some_and(|message| message.contains(UV_RESOLUTION_FAILURE))
        })
        .unwrap_or_else(|| panic!("the project's log lacks uv's line: {:#?}", page.records));
    assert_eq!(
        uv_line["runtime_id"].as_str(),
        Some(runner.runtime_id().to_string().as_str())
    );
}

#[test]
#[serial]
fn a_run_whose_venv_uv_cannot_make_unloads_and_fails_every_record_of_the_project() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();
    let running = runner.loaded_project_of_the_id(&camera).unwrap();
    std::fs::remove_dir_all(project.path().join(".venv")).unwrap();
    let stub_uv = StubRuntimeUnitUv::failing_writing(UV_RESOLUTION_FAILURE);
    stub_uv.handed_to(&runner);

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();

    let (loaded_project, failed_because) = the_one_failed_project_of(&run);
    assert_eq!(loaded_project.project_id, camera);
    assert!(
        failed_because.contains(UV_RESOLUTION_FAILURE),
        "{failed_because}"
    );
    assert!(running.has_ended());
    assert!(the_record_of(state_directory.path(), &camera).is_failed());
}

#[test]
#[serial]
fn a_run_on_a_runtime_given_no_uv_holds_each_project_failed_saying_the_unit_carries_none() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("camera"));

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();

    let (loaded_project, failed_because) = the_one_failed_project_of(&run);
    assert!(
        failed_because.contains(
            "the runtime unit carries no uv; rebuild it with `cargo xtask build-runtime`"
        ),
        "{failed_because}"
    );
    assert_eq!(
        loaded_project.project_location,
        project.location_of("camera")
    );
    assert!(
        runner
            .loaded_project_of_the_id(&loaded_project.project_id)
            .unwrap()
            .is_held_from_its_document()
    );
}

#[test]
fn a_runtime_handed_its_uv_twice_refuses_the_second() {
    let runner = a_runner_recording_its_projects_in(None);
    runner
        .set_runtime_unit_uv_executable(PathBuf::from("/opt/tatolab/bin/uv"))
        .unwrap();

    let refusal = refusal_of(runner.set_runtime_unit_uv_executable(PathBuf::from("/elsewhere/uv")));

    assert!(refusal.contains("/opt/tatolab/bin/uv"), "{refusal}");
}

fn a_from_scratch_request_of(
    project_directory: &Path,
    removes_unrecorded_import_folders: bool,
) -> ProjectOpenOrReloadRequest {
    ProjectOpenOrReloadRequest {
        project_directory: project_directory.to_path_buf(),
        from_scratch: Some(ProjectLoadedFromScratch {
            removes_unrecorded_import_folders,
        }),
    }
}

fn the_runtime_version_last_updated_with(project: &ProjectWithGraphDocuments) -> Option<String> {
    the_runtime_version_the_project_was_last_updated_with(
        project.path(),
        &TatolabProjectFile::read_from_project_directory(project.path()).expect("the project"),
    )
}

/// `project` given a folder under its `imports/` that its project file records no import in.
fn an_unrecorded_import_folder_in(project: &ProjectWithGraphDocuments) -> PathBuf {
    let folder = project.path().join("imports").join("left-behind");
    create_directory_and_its_missing_parents_at_the_process_umask(&folder)
        .expect("the unrecorded import folder");
    std::fs::write(folder.join("node.py"), "").expect("a file in it");
    folder
}

#[test]
#[serial]
fn a_from_scratch_reload_makes_the_venv_again_and_records_the_project_updated_with_this_runtime() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let stub_uv = StubRuntimeUnitUv::making_the_venv_moved_aside_from(&project);
    stub_uv.handed_to(&runner);
    let opened = runner
        .open_project(project_open_or_reload_request_of(project.path()))
        .expect("an open of a project is queued");
    the_project_action_once_finished(&runner, &opened.action_id);
    assert_eq!(stub_uv.runs(), ["sync"]);
    let camera = project.project_id_of("camera");
    let project_the_open_loaded = runner.loaded_project_of_the_id(&camera).unwrap();
    let updated_with_before = the_runtime_version_last_updated_with(&project);
    let marker_in_the_venv_the_open_made = project.path().join(".venv").join("made-by-the-open");
    std::fs::write(&marker_in_the_venv_the_open_made, "").unwrap();
    let unrecorded_import_folder = an_unrecorded_import_folder_in(&project);

    let queued = runner
        .reload_project(a_from_scratch_request_of(project.path(), false))
        .expect("a from-scratch reload of an open project is queued");
    let reloaded = the_project_action_once_finished(&runner, &queued.action_id);

    assert_eq!(
        reloaded.state,
        ProjectLifecycleActionState::Done,
        "{reloaded:?}"
    );
    assert_eq!(
        stub_uv.runs(),
        ["sync", "sync"],
        "a venv whose interpreter runs is made again all the same"
    );
    assert!(project.interpreter().is_file());
    assert!(
        !marker_in_the_venv_the_open_made.exists(),
        "the venv the open made is removed, not synced over"
    );
    assert_ne!(
        updated_with_before.as_deref(),
        Some(env!("CARGO_PKG_VERSION")),
        "the fixture's project was not yet updated with this runtime"
    );
    assert_eq!(
        the_runtime_version_last_updated_with(&project).as_deref(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert!(
        unrecorded_import_folder.is_dir(),
        "an unrecorded import folder stays unless its removal was asked for"
    );
    assert!(
        !Arc::ptr_eq(
            &project_the_open_loaded,
            &runner.loaded_project_of_the_id(&camera).unwrap()
        ),
        "the project is loaded again though its node code is as it was"
    );
}

#[test]
#[serial]
fn a_reload_from_scratch_brings_back_a_comp_unloaded_so_its_venv_can_be_removed() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let another_project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("sound"));
    let stub_uv = StubRuntimeUnitUv::making_the_venv_moved_aside_from(&project);
    stub_uv.handed_to(&runner);
    for opened in [&project, &another_project] {
        runner
            .load_the_project_off_its_queue(opened.run_request())
            .unwrap();
    }
    let camera = project.project_id_of("camera");
    let running = runner.loaded_project_of_the_id(&camera).unwrap();

    runner.unload_every_comp_running_from_the_venv_of(project.path());

    assert!(running.has_ended());
    assert!(
        runner
            .loaded_project_of_the_id_when_loaded(&camera)
            .is_none()
    );
    assert!(
        runner
            .loaded_project_of_the_id_when_loaded(&another_project.project_id_of("sound"))
            .is_some()
    );

    let queued = runner
        .reload_project(a_from_scratch_request_of(project.path(), false))
        .expect("the project is still open, so its reload is queued");
    let reloaded = the_project_action_once_finished(&runner, &queued.action_id);

    assert_eq!(
        reloaded.state,
        ProjectLifecycleActionState::Done,
        "{reloaded:?}"
    );
    assert!(
        !runner
            .loaded_project_of_the_id(&camera)
            .unwrap()
            .has_ended()
    );
}

#[cfg(target_os = "linux")]
#[test]
#[serial]
fn a_from_scratch_open_asked_to_moves_each_unrecorded_import_folder_to_the_trash() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let data_home = a_temporary_directory_at_owner_only_mode().unwrap();
    // SAFETY: the test is serial, so no other thread reads the environment meanwhile.
    unsafe { std::env::set_var("XDG_DATA_HOME", data_home.path()) };
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let stub_uv = StubRuntimeUnitUv::making_the_venv_moved_aside_from(&project);
    stub_uv.handed_to(&runner);
    let unrecorded_import_folder = an_unrecorded_import_folder_in(&project);

    let queued = runner
        .open_project(a_from_scratch_request_of(project.path(), true))
        .expect("a from-scratch open is queued");
    let opened = the_project_action_once_finished(&runner, &queued.action_id);
    unsafe { std::env::remove_var("XDG_DATA_HOME") };

    assert_eq!(
        opened.state,
        ProjectLifecycleActionState::Done,
        "{opened:?}"
    );
    assert!(!unrecorded_import_folder.exists());
    assert!(
        data_home
            .path()
            .join("Trash/files/left-behind/node.py")
            .is_file(),
        "its owner can put the folder back"
    );
    assert_eq!(
        the_runtime_version_last_updated_with(&project).as_deref(),
        Some(env!("CARGO_PKG_VERSION"))
    );
}

#[test]
#[serial]
fn a_from_scratch_open_on_a_runtime_given_no_uv_fails_with_nothing_of_the_project_removed() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let marker_in_the_venv = project.path().join(".venv").join("made-before");
    std::fs::write(&marker_in_the_venv, "").unwrap();
    let unrecorded_import_folder = an_unrecorded_import_folder_in(&project);

    let queued = runner
        .open_project(a_from_scratch_request_of(project.path(), true))
        .expect("a from-scratch open is queued");
    the_project_action_once_finished(&runner, &queued.action_id);

    assert!(unrecorded_import_folder.is_dir());
    assert!(marker_in_the_venv.is_file());
    let listed = runner.list_open_projects();
    assert!(
        !listed.is_empty()
            && listed.iter().all(|listing| listing
                .failed_because
                .as_deref()
                .is_some_and(|why| why.contains("the runtime unit carries no uv"))),
        "{listed:?}"
    );
}

#[test]
#[serial]
fn a_from_scratch_open_whose_first_party_packages_do_not_move_fails_and_leaves_the_project_not_updated()
 {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    std::fs::write(
        project.path().join("uv.lock"),
        "version = 1\nrequires-python = \">=3.12\"\n\n[[package]]\nname = \"tatolab-sdk\"\n\
         version = \"0.0.1\"\nsource = { registry = \"https://get.tatolab.com/simple/\" }\n",
    )
    .unwrap();
    let stub_uv = StubRuntimeUnitUv::failing_writing("error: no version of tatolab-sdk");
    stub_uv.handed_to(&runner);
    let updated_with_before = the_runtime_version_last_updated_with(&project);

    let queued = runner
        .open_project(a_from_scratch_request_of(project.path(), false))
        .expect("a from-scratch open is queued");
    the_project_action_once_finished(&runner, &queued.action_id);

    assert_eq!(
        stub_uv.runs(),
        [format!(
            "lock --upgrade-package tatolab-sdk<={}",
            env!("CARGO_PKG_VERSION")
        )],
        "the move fails before any sync"
    );
    assert_eq!(
        the_runtime_version_last_updated_with(&project),
        updated_with_before
    );
    let listed = runner.list_open_projects();
    assert!(
        !listed.is_empty()
            && listed.iter().all(|listing| listing
                .failed_because
                .as_deref()
                .is_some_and(|why| why.contains("no version of tatolab-sdk"))),
        "each project is failed in uv's words: {listed:?}"
    );
}

#[test]
#[serial]
fn a_from_scratch_open_whose_venv_is_not_made_leaves_the_project_not_updated() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let stub_uv = StubRuntimeUnitUv::failing_writing(UV_RESOLUTION_FAILURE);
    stub_uv.handed_to(&runner);
    let updated_with_before = the_runtime_version_last_updated_with(&project);

    let queued = runner
        .open_project(a_from_scratch_request_of(project.path(), false))
        .expect("a from-scratch open is queued");
    the_project_action_once_finished(&runner, &queued.action_id);

    assert_eq!(
        the_runtime_version_last_updated_with(&project),
        updated_with_before
    );
    let listed = runner.list_open_projects();
    assert!(
        !listed.is_empty()
            && listed.iter().all(|listing| listing
                .failed_because
                .as_deref()
                .is_some_and(|why| why.contains("No solution found"))),
        "each project is failed in uv's words: {listed:?}"
    );
}
