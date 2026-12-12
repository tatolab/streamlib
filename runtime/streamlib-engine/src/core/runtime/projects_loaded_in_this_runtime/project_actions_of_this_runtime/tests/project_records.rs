// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

#[test]
#[serial]
fn an_action_naming_no_project_the_runtime_holds_is_refused_naming_the_loaded_and_recorded_ones() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    a_project_its_host_loaded(&runner, &project, "hosted-one");
    let mut closed = a_record_of(&project, "recorded-one");
    closed.closed = true;
    records_in(state_directory.path()).write(&closed).unwrap();
    let hosted_one = project.project_id_of("hosted-one");
    let recorded_one = project.project_id_of("recorded-one");

    let refusal = refusal_of(runner.remove_one_project("absent"));

    assert!(refusal.contains("`absent`"), "{refusal}");
    assert!(refusal.contains(&hosted_one), "{refusal}");
    assert!(
        refusal.contains(&format!("{recorded_one} (closed)")),
        "{refusal}"
    );
}

#[test]
#[serial]
fn a_project_action_finds_a_comp_by_its_exact_id_alone() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    let hosted = a_project_its_host_loaded(&runner, &project, "camera");
    let camera = project.project_id_of("camera");
    let mut closed = a_record_of(&project, "microphone");
    closed.closed = true;
    records_in(state_directory.path()).write(&closed).unwrap();
    let microphone = project.project_id_of("microphone");

    for spelled_otherwise in [
        camera.to_uppercase(),
        format!(" {camera}"),
        "camera".to_string(),
    ] {
        let refusal = refusal_of(runner.remove_one_project(&spelled_otherwise));

        assert!(refusal.contains("no project with the id"), "{refusal}");
    }
    assert!(!hosted.has_ended());
    assert_eq!(runner.ids_of_the_loaded_projects(), [camera]);
    assert_eq!(
        the_current_record_in(state_directory.path(), &microphone),
        Some(closed)
    );
}

#[test]
#[serial]
fn removing_a_recorded_project_unloads_it_and_forgets_its_record() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let (project, closed_project) = (
        ProjectWithGraphDocuments::with_no_venv(),
        ProjectWithGraphDocuments::with_no_venv(),
    );
    let camera = project.project_id_of("camera");
    let microphone = closed_project.project_id_of("microphone");
    let running = a_recorded_project_loaded_without_its_start(
        &runner,
        state_directory.path(),
        &a_record_of(&project, "camera"),
    );
    let mut closed = a_record_of(&closed_project, "microphone");
    closed.closed = true;
    records_in(state_directory.path()).write(&closed).unwrap();

    assert_eq!(
        runner.remove_one_project(&camera).unwrap(),
        ProjectRemoveOutcome {
            project_id: camera.clone(),
            unloaded: true,
            forgotten: true,
        }
    );
    assert_eq!(
        runner.remove_one_project(&microphone).unwrap(),
        ProjectRemoveOutcome {
            project_id: microphone.clone(),
            unloaded: false,
            forgotten: true,
        }
    );

    assert!(running.has_ended());
    assert!(runner.list_open_projects().is_empty());
    assert!(records_in(state_directory.path()).read_every().is_empty());
}

#[test]
#[serial]
fn a_project_is_shown_under_its_name_loaded_or_not_and_after_a_restart_whatever_its_comps_write() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let (project, closed_project) = (
        ProjectWithGraphDocuments::with_no_venv(),
        ProjectWithGraphDocuments::with_no_venv(),
    );
    for (holding, comp_name, display_name) in [
        (&project, "camera", "Hello camera"),
        (&closed_project, "microphone", "  Desk mic ✨  "),
    ] {
        let mut graph = the_graph_of_a_comp_named(comp_name);
        graph["display_name"] = serde_json::json!(display_name);
        holding.write_the_graph_document(graph);
    }
    let mut expected = vec![
        (
            project.project_id_of("camera"),
            TEST_PROJECT_NAME.to_string(),
        ),
        (
            closed_project.project_id_of("microphone"),
            TEST_PROJECT_NAME.to_string(),
        ),
    ];
    expected.sort_by(|first, second| first.0.cmp(&second.0));
    let shown_as = |runner: &Runner| -> Vec<(String, String)> {
        runner
            .list_open_projects()
            .into_iter()
            .map(|listing| (listing.project_id, listing.display_name))
            .collect()
    };
    {
        let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
        let running = a_recorded_project_loaded_without_its_start(
            &runner,
            state_directory.path(),
            &a_record_of(&project, "camera"),
        );
        let mut closed = a_record_of(&closed_project, "microphone");
        closed.closed = true;
        records_in(state_directory.path()).write(&closed).unwrap();

        assert_eq!(running.display_name(), TEST_PROJECT_NAME);
        assert_eq!(shown_as(&runner), expected);
    }

    let fresh_runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    assert_eq!(shown_as(&fresh_runner), expected);
}

#[test]
#[serial]
fn a_loaded_project_is_shown_under_the_name_it_is_given_and_keeps_its_id() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    let running = a_recorded_project_loaded_without_its_start(
        &runner,
        state_directory.path(),
        &a_record_of(&project, "camera"),
    );

    let shown = runner.show_the_comp_of_a_comp_asset_under(
        project.project,
        project.project,
        "Hello camera",
    );

    assert_eq!(shown, Some(camera.clone()));
    assert_eq!(running.display_name(), "Hello camera");
    assert_eq!(
        running.project_id(),
        camera,
        "a new name never changes the id"
    );
    assert_eq!(
        runner.show_the_comp_of_a_comp_asset_under(
            project.project,
            project.comp_asset_of("camera"),
            "Desk mic",
        ),
        None,
        "a comp runs in its project, which a comp's new name never renames"
    );
}

#[test]
#[serial]
fn the_listing_names_each_project_by_id_display_name_and_location_and_one_not_loaded_counts_no_node()
 {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    // Each its own project, which runs as one unit.
    let project_of: std::collections::HashMap<&str, ProjectWithGraphDocuments> =
        ["a-hosted", "b-recorded", "c-closed", "d-not-re-loaded"]
            .into_iter()
            .map(|comp_name| {
                let project = ProjectWithGraphDocuments::with_no_venv();
                project.write_the_graph_document(the_graph_of_a_comp_named(comp_name));
                (comp_name, project)
            })
            .collect();
    a_project_its_host_loaded(&runner, &project_of["a-hosted"], "a-hosted");
    a_recorded_project_loaded_without_its_start(
        &runner,
        state_directory.path(),
        &a_record_of(&project_of["b-recorded"], "b-recorded"),
    );
    let mut closed = a_record_of(&project_of["c-closed"], "c-closed");
    closed.closed = true;
    records_in(state_directory.path()).write(&closed).unwrap();
    records_in(state_directory.path())
        .write(&a_record_of(
            &project_of["d-not-re-loaded"],
            "d-not-re-loaded",
        ))
        .unwrap();

    let listing_of = |function_name: &str, state, node_count, condition| OpenProjectListing {
        project_id: project_of[function_name].project_id_of(function_name),
        display_name: TEST_PROJECT_NAME.to_string(),
        project_location: Some(project_of[function_name].location_of(function_name)),
        state,
        node_count,
        failed_because: None,
        condition,
        capture_devices_whose_access_was_never_asked_for: Vec::new(),
        project_action_under_way: None,
        project_time_held: false,
    };
    let mut expected = [
        OpenProjectListing {
            display_name: project_of["a-hosted"].project_id_of("a-hosted"),
            ..listing_of(
                "a-hosted",
                OpenProjectListingState::Running,
                Some(1),
                ProjectConditionOnTheWire::healthy(ProjectLoadOnTheWire::Loaded),
            )
        },
        listing_of(
            "b-recorded",
            OpenProjectListingState::Running,
            Some(1),
            ProjectConditionOnTheWire::healthy(ProjectLoadOnTheWire::Loaded),
        ),
        listing_of(
            "c-closed",
            OpenProjectListingState::Closed,
            None,
            ProjectConditionOnTheWire::healthy(ProjectLoadOnTheWire::NotLoaded),
        ),
        listing_of(
            "d-not-re-loaded",
            OpenProjectListingState::Running,
            None,
            ProjectConditionOnTheWire::healthy(ProjectLoadOnTheWire::NotLoaded),
        ),
    ];
    expected.sort_by(|first, second| first.project_id.cmp(&second.project_id));
    assert_eq!(runner.list_open_projects(), expected);
}

#[test]
#[serial]
fn a_failed_record_not_loaded_is_listed_not_loaded_and_failed_with_its_kind_and_recovery() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    let mut failed = a_record_of(&project, "camera");
    failed.fail_as(
        ProjectFailureKind::KeepsCrashingTheRuntime,
        "it was implicated in the runtime's last 2 crashes in a row".to_owned(),
    );
    records_in(state_directory.path()).write(&failed).unwrap();

    let listed = runner
        .list_open_projects()
        .into_iter()
        .find(|listed| listed.project_id == failed.project_id)
        .unwrap();

    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert_eq!(
        listed.condition,
        ProjectConditionOnTheWire {
            load: ProjectLoadOnTheWire::NotLoaded,
            health: ProjectHealthOnTheWire::Failed,
            diagnostics: vec![DiagnosticOnTheWire::of(
                DiagnosticKindOnTheWire::KeepsCrashingTheRuntime,
                DiagnosticPlaceOnTheWire::Project,
                "it was implicated in the runtime's last 2 crashes in a row".to_owned(),
            )],
        }
    );
    assert_eq!(
        listed.condition.diagnostics[0].recovery,
        streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticRecoveryOnTheWire::RetryTheLoad
    );
}

#[test]
#[serial]
fn a_record_an_earlier_runtime_wrote_is_listed_failed_never_loaded_and_removed_by_its_file_name() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let earlier_record_path = state_directory.path().join("main.json");
    let earlier_record_bytes = serde_json::to_vec(&serde_json::json!({
        "schema_version": 2,
        "comp_name": "main",
        "project_directory": "/home/someone/hello",
        "interpreter": "/home/someone/hello/.venv/bin/python",
        "project_function": null,
        "graph": {"project_id": "main", "nodes": [], "links": []},
        "stopped": false,
        "failed_because": null,
        "runtime_crashes_in_a_row_implicating_it": 0,
        "exposure_rulings": [],
    }))
    .unwrap();
    std::fs::write(&earlier_record_path, &earlier_record_bytes).unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(&a_crash_pinned_on(
        &["main"],
    ));
    let reloads = runner.reload_every_recorded_project_not_closed_at_once();
    let listing = runner.list_open_projects();

    assert_eq!(
        std::fs::read(&earlier_record_path).unwrap(),
        earlier_record_bytes,
        "neither the crash count nor the re-load rewrites it"
    );
    let [
        ProjectReloadAtTheStart::SkippedAsFailed {
            project_id,
            failed_because,
        },
    ] = reloads.as_slice()
    else {
        panic!("the record is skipped as failed: {reloads:?}");
    };
    assert_eq!(project_id, "main");
    assert!(
        failed_because.contains("an earlier runtime recorded it"),
        "{failed_because}"
    );
    let [listed] = listing.as_slice() else {
        panic!("the one record is listed: {listing:?}");
    };
    assert_eq!(listed.project_id, "main");
    assert_eq!(listed.display_name, "main");
    assert_eq!(listed.project_location, None);
    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert_eq!(listed.node_count, None);
    let listed_failed_because = listed.failed_because.as_deref().unwrap_or_default();
    assert!(
        listed_failed_because.contains("an earlier runtime recorded it")
            && listed_failed_because.contains("/home/someone/hello"),
        "{listed_failed_because}"
    );
    assert!(runner.ids_of_the_loaded_projects().is_empty());

    assert_eq!(
        runner.remove_one_project("main").unwrap(),
        ProjectRemoveOutcome {
            project_id: "main".to_string(),
            unloaded: false,
            forgotten: true,
        }
    );
    assert!(!earlier_record_path.exists());
    assert!(runner.list_open_projects().is_empty());
}

#[test]
#[serial]
fn a_run_leaves_a_project_its_host_loaded_and_replaces_its_own_record() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("studio"));
    let hosting = ProjectWithGraphDocuments::with_no_venv();
    let hosted = a_project_its_host_loaded(&runner, &hosting, "camera");
    let record = a_record_of(&project, "recorded-camera");
    let recorded =
        a_recorded_project_loaded_without_its_start(&runner, state_directory.path(), &record);

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();

    let (loaded_project, _, _) = the_one_running_project_of(&run);
    assert_eq!(loaded_project.project_id, project.project_id_of("studio"));
    assert!(loaded_project.replaced_a_recorded_comp);
    assert!(!hosted.has_ended());
    assert!(
        recorded.has_ended(),
        "the run replaced the recorded project"
    );
    let mut loaded = runner.ids_of_the_loaded_projects();
    loaded.sort();
    let mut expected = vec![
        hosting.project_id_of("camera"),
        project.project_id_of("studio"),
    ];
    expected.sort();
    assert_eq!(
        loaded, expected,
        "the host's project is left loaded beside the run's"
    );
}

// The tests below start projects, which needs the engine's GPU context.

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
#[serial]
fn two_projects_of_one_project_name_run_side_by_side_under_two_ids_and_neither_is_refused() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let main_worktree = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("main"));
    let second_worktree = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("main"));

    let first_run = runner
        .load_the_project_off_its_queue(main_worktree.run_request())
        .expect("the first worktree's project runs");
    let second_run = runner
        .load_the_project_off_its_queue(second_worktree.run_request())
        .expect("the second worktree's project runs beside it");
    let (first, _, _) = the_one_running_project_of(&first_run);
    let (second, _, _) = the_one_running_project_of(&second_run);

    assert_eq!(first.project_id, main_worktree.project_id_of("main"));
    assert_eq!(second.project_id, second_worktree.project_id_of("main"));
    assert_ne!(first.project_id, second.project_id);
    assert_eq!(
        (first.display_name.as_str(), second.display_name.as_str()),
        (TEST_PROJECT_NAME, TEST_PROJECT_NAME)
    );
    let mut loaded_ids = runner.ids_of_the_loaded_projects();
    loaded_ids.sort();
    let mut expected_ids = vec![first.project_id.clone(), second.project_id.clone()];
    expected_ids.sort();
    assert_eq!(loaded_ids, expected_ids);
    assert!(the_current_record_in(state_directory.path(), &first.project_id).is_some());
    assert!(the_current_record_in(state_directory.path(), &second.project_id).is_some());

    let rerun = runner
        .load_the_project_off_its_queue(main_worktree.run_request())
        .expect("the first worktree runs again");
    let (rerun, _, _) = the_one_running_project_of(&rerun);
    assert_eq!(rerun.project_id, first.project_id, "a re-run keeps its id");
    assert!(rerun.replaced_a_recorded_comp);
    assert_eq!(records_in(state_directory.path()).read_every().len(), 2);
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
#[serial]
fn a_run_starts_the_project_under_its_locations_id_and_records_it() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let camera_project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let preview_project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("preview"));
    let camera = camera_project.project_id_of("camera");
    let preview = preview_project.project_id_of("preview");

    let camera_outcome = runner
        .load_the_project_off_its_queue(camera_project.run_request())
        .expect("the camera project runs");
    let preview_outcome = runner
        .load_the_project_off_its_queue(preview_project.run_request())
        .expect("the preview project runs");
    let (camera_run, _, camera_node_count) = the_one_running_project_of(&camera_outcome);
    let (preview_run, _, _) = the_one_running_project_of(&preview_outcome);

    assert_eq!(camera_run.project_id, camera);
    assert_eq!(
        camera_run.display_name, TEST_PROJECT_NAME,
        "an open project is shown under its project's name"
    );
    assert_eq!(
        camera_run.project_location,
        camera_project.location_of("camera")
    );
    assert_eq!(camera_node_count, 1);
    assert!(!camera_run.replaced_a_recorded_comp);
    assert_eq!(camera_outcome.project_directory, camera_project.path());
    assert_eq!(preview_run.project_id, preview);
    assert_eq!(preview_run.display_name, TEST_PROJECT_NAME);
    assert_eq!(
        the_current_record_in(state_directory.path(), &camera),
        Some(a_record_of(&camera_project, "camera"))
    );
    assert_eq!(
        the_current_record_in(state_directory.path(), &preview),
        Some(a_record_of(&preview_project, "preview"))
    );
    let mut expected_listing = [
        OpenProjectListing {
            project_id: camera.clone(),
            display_name: TEST_PROJECT_NAME.to_string(),
            project_location: Some(camera_project.location_of("camera")),
            state: OpenProjectListingState::Running,
            node_count: Some(1),
            failed_because: None,
            condition: ProjectConditionOnTheWire::healthy(ProjectLoadOnTheWire::Loaded),
            capture_devices_whose_access_was_never_asked_for: Vec::new(),
            project_action_under_way: None,
            project_time_held: false,
        },
        OpenProjectListing {
            project_id: preview.clone(),
            display_name: TEST_PROJECT_NAME.to_string(),
            project_location: Some(preview_project.location_of("preview")),
            state: OpenProjectListingState::Running,
            node_count: Some(1),
            failed_because: None,
            condition: ProjectConditionOnTheWire::healthy(ProjectLoadOnTheWire::Loaded),
            capture_devices_whose_access_was_never_asked_for: Vec::new(),
            project_action_under_way: None,
            project_time_held: false,
        },
    ];
    expected_listing.sort_by(|first, second| first.project_id.cmp(&second.project_id));
    assert_eq!(runner.list_open_projects(), expected_listing);
    let running = runner.loaded_project_of_the_id(&camera).unwrap();
    assert_eq!(
        running.status(),
        crate::core::runtime::RuntimeStatus::Started
    );
    assert_eq!(
        running.holding(),
        LoadedProjectHolding::RecordedByTheRuntime
    );
    assert_eq!(
        running.to_json().unwrap()["project_id"],
        serde_json::json!(camera),
        "the loaded graph's project is the id"
    );
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
#[serial]
fn a_run_of_the_records_location_replaces_it_under_its_id_shown_under_its_projects_name() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    let first_run = runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();
    let (first, first_project_tag, _) = the_one_running_project_of(&first_run);
    let mut changed_source = the_graph_of_a_comp_named("camera");
    changed_source["display_name"] = serde_json::json!("Front camera");
    project.write_the_graph_document(changed_source);

    let replaced_run = runner
        .load_the_project_off_its_queue(project.run_request())
        .expect("the recorded comp is replaced");
    let (replaced, replaced_comp_tag, _) = the_one_running_project_of(&replaced_run);

    assert_eq!(
        first.display_name, TEST_PROJECT_NAME,
        "an open project is shown under its project's name"
    );
    assert!(replaced.replaced_a_recorded_comp);
    assert_eq!(replaced.project_id, camera);
    assert_eq!(
        replaced.display_name, TEST_PROJECT_NAME,
        "a comp's display name is not its project's"
    );
    assert_ne!(replaced_comp_tag, first_project_tag);
    let running = runner.loaded_project_of_the_id(&camera).unwrap();
    assert_eq!(running.project_tag(), replaced_comp_tag);
    assert_eq!(running.display_name(), TEST_PROJECT_NAME);

    assert_eq!(records_in(state_directory.path()).read_every().len(), 1);
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
#[serial]
fn a_run_records_its_project_before_the_start_and_a_refused_start_holds_it_recorded_failed() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let records_seen_by_the_start = Arc::new(Mutex::new(None));
    let records_the_start_saw = Arc::clone(&records_seen_by_the_start);
    let projects_directory = state_directory.path().to_path_buf();
    runner
        .install_setup_hook(move |_| {
            *records_the_start_saw.lock() =
                Some(records_in(&projects_directory).read_every().len());
            Err(Error::Configuration("the setup hook refuses".into()))
        })
        .unwrap();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .expect("a refused start is a failed project, not a refused run");

    let (loaded_project, failed_because) = the_one_failed_project_of(&run);
    assert!(
        failed_because.contains("the setup hook refuses"),
        "{failed_because}"
    );
    assert_eq!(
        *records_seen_by_the_start.lock(),
        Some(1),
        "the project is recorded before its start, so a crash in the start is counted"
    );
    assert!(
        runner
            .loaded_project_of_the_id(&loaded_project.project_id)
            .unwrap()
            .is_held_from_its_document(),
        "the project whose start was refused stays held"
    );
    let recorded = the_record_of(state_directory.path(), &loaded_project.project_id);
    assert_eq!(recorded.failed_because.as_deref(), Some(failed_because));
}
