// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

#[test]
#[serial]
fn the_reload_at_the_start_reads_each_records_graph_documents_and_leaves_out_a_comp_that_does_not_load()
 {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let (camera_project, project) = (
        ProjectWithGraphDocuments::with_no_venv().given_a_venv(),
        ProjectWithGraphDocuments::with_no_venv().given_a_venv(),
    );
    camera_project.hold_the_projects(&["camera"], &[]);
    project.hold_the_projects(&["camera"], &["broken"]);
    for (holding, comp_name) in [(&camera_project, "camera"), (&project, "broken")] {
        records_in(state_directory.path())
            .write(&a_record_of(holding, comp_name))
            .unwrap();
    }
    let with_a_broken_comp = project.project_id_of("broken");

    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    for reloaded in [
        camera_project.project_id_of("camera"),
        with_a_broken_comp.clone(),
    ] {
        assert!(
            reloads.iter().any(|reload| matches!(
                reload,
                ProjectReloadAtTheStart::Reloaded { project_id } if *project_id == reloaded
            )),
            "{reloads:?}"
        );
    }
    assert_eq!(
        the_comps_the_root_places(&runner, &with_a_broken_comp),
        ["camera"]
    );
    assert!(
        the_comps_the_project_leaves_out(&runner, &with_a_broken_comp)
            .iter()
            .any(|(comp, words)| comp == "broken" && words.contains("does not load"))
    );
}

#[test]
#[serial]
fn reloading_holds_each_recorded_project_whose_venv_cannot_be_made_failed_and_keeps_going() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let (project, microphone_project, closed_project) = (
        ProjectWithGraphDocuments::with_no_venv(),
        ProjectWithGraphDocuments::with_no_venv(),
        ProjectWithGraphDocuments::with_no_venv(),
    );
    let records = records_in(state_directory.path());
    for (holding, function_name) in [
        (&project, "a-camera"),
        (&microphone_project, "c-microphone"),
    ] {
        holding.write_the_graph_document(the_graph_of_a_comp_named(function_name));
        records.write(&a_record_of(holding, function_name)).unwrap();
    }
    let malformed = state_directory.path().join("b-malformed.json");
    std::fs::write(&malformed, b"{").unwrap();
    let mut closed = a_record_of(&closed_project, "d-closed");
    closed.mark_closed();
    records.write(&closed).unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    assert_eq!(reloads.len(), 3, "{reloads:?}");
    let mut ids_not_reloaded = Vec::new();
    let mut unreadable_paths = Vec::new();
    for reload in &reloads {
        match reload {
            ProjectReloadAtTheStart::HeldFromItsDocument { project_id } => {
                let failed_because = records
                    .read(project_id)
                    .ok()
                    .flatten()
                    .and_then(|read| match read {
                        ProjectRecordAsRead::Current(record) => record.failed_because,
                        ProjectRecordAsRead::RecordedByAnEarlierRuntime(_) => None,
                    })
                    .expect("the project is recorded failed");
                assert!(
                    failed_because.contains(
                        &*crate::core::runtime::the_projects_venv_interpreter(Path::new(""))
                            .to_string_lossy()
                    ),
                    "{failed_because}"
                );
                assert!(failed_because.contains("carries no uv"), "{failed_because}");
                ids_not_reloaded.push(project_id.clone());
            }
            ProjectReloadAtTheStart::RecordUnreadable(unreadable) => {
                unreadable_paths.push(unreadable.path.clone());
            }
            other => {
                panic!("only the two recorded projects and the malformed record: {other:?}")
            }
        }
    }
    ids_not_reloaded.sort();
    let mut expected_ids = vec![
        project.project_id_of("a-camera"),
        microphone_project.project_id_of("c-microphone"),
    ];
    expected_ids.sort();
    assert_eq!(ids_not_reloaded, expected_ids);
    assert_eq!(unreadable_paths, [malformed]);
    let mut loaded = runner.ids_of_the_loaded_projects();
    loaded.sort();
    assert_eq!(loaded, expected_ids, "each is held to read and edit");
    assert_eq!(records.read_every().len(), 4, "every record stays");
}

#[test]
#[serial]
fn a_recorded_project_closed_or_removed_between_the_listing_and_its_reload_stays_unloaded() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let (project, removed_project) = (
        ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera")),
        ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera")),
    );
    let records = records_in(state_directory.path());
    for (holding, function_name) in [(&project, "a-closed"), (&removed_project, "b-removed")] {
        records.write(&a_record_of(holding, function_name)).unwrap();
    }
    let listed = records.read_every();
    let mut closed_since =
        the_record_of(state_directory.path(), &project.project_id_of("a-closed"));
    closed_since.mark_closed();
    records.write(&closed_since).unwrap();
    assert!(
        records
            .remove(&removed_project.project_id_of("b-removed"))
            .unwrap()
    );

    let reloads = runner.reload_each_recorded_project_listed(
        &records,
        listed,
        &is_the_machines_shutdown_requested,
    );

    assert!(reloads.is_empty(), "neither is reported: {reloads:?}");
    assert!(runner.ids_of_the_loaded_projects().is_empty());
    assert_eq!(
        records.read_every(),
        vec![Ok(ProjectRecordAsRead::Current(closed_since))]
    );
}

#[test]
#[serial]
fn a_record_unreadable_by_its_reload_is_reported_unreadable_by_its_path() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    let records = records_in(state_directory.path());
    records.write(&a_record_of(&project, "camera")).unwrap();
    let listed = records.read_every();
    let record_path_malformed_since_the_listing = records
        .record_path_of(&project.project_id_of("camera"))
        .unwrap();
    std::fs::write(&record_path_malformed_since_the_listing, b"{").unwrap();

    let reloads = runner.reload_each_recorded_project_listed(
        &records,
        listed,
        &is_the_machines_shutdown_requested,
    );

    let [ProjectReloadAtTheStart::RecordUnreadable(unreadable)] = reloads.as_slice() else {
        panic!("the record is reported unreadable: {reloads:?}");
    };
    assert_eq!(unreadable.path, record_path_malformed_since_the_listing);
    assert!(runner.ids_of_the_loaded_projects().is_empty());
    assert!(
        record_path_malformed_since_the_listing.is_file(),
        "the record is left in place"
    );
}

#[test]
#[serial]
fn a_recorded_project_loaded_between_the_listing_and_its_reload_is_left_as_it_is() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv();
    let record = a_record_of(&project, "camera");
    records_in(state_directory.path()).write(&record).unwrap();
    let listed = records_in(state_directory.path()).read_every();
    let loaded_since =
        a_recorded_project_loaded_without_its_start(&runner, state_directory.path(), &record);

    let reloads = runner.reload_each_recorded_project_listed(
        &records_in(state_directory.path()),
        listed,
        &is_the_machines_shutdown_requested,
    );

    assert!(reloads.is_empty(), "nothing is reported: {reloads:?}");
    assert_eq!(
        runner
            .loaded_project_of_the_id(&record.project_id)
            .unwrap()
            .project_tag(),
        loaded_since.project_tag()
    );
    assert!(!loaded_since.has_ended());
}

#[test]
#[serial]
fn a_recorded_project_implicated_in_two_crashes_in_a_row_is_failed_naming_the_last_cause() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let (project, steady_project) = (
        ProjectWithGraphDocuments::with_no_venv().given_a_venv(),
        ProjectWithGraphDocuments::with_no_venv().given_a_venv(),
    );
    for (holding, function_name) in [(&project, "crasher"), (&steady_project, "steady")] {
        records_in(state_directory.path())
            .write(&a_record_of(holding, function_name))
            .unwrap();
    }
    let crasher = project.project_id_of("crasher");
    let steady = steady_project.project_id_of("steady");
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    let failed_by_the_first = runner
        .count_the_previous_runtime_runs_end_against_the_recorded_projects(&a_crash_pinned_on(&[
            &crasher,
        ]));

    assert!(failed_by_the_first.is_empty(), "{failed_by_the_first:?}");
    let crasher_record = the_record_of(state_directory.path(), &crasher);
    assert_eq!(crasher_record.runtime_crashes_in_a_row_implicating_it, 1);
    assert!(!crasher_record.is_failed());

    let failed_by_the_second = runner
        .count_the_previous_runtime_runs_end_against_the_recorded_projects(&a_crash_pinned_on(&[
            &crasher,
        ]));

    assert_eq!(failed_by_the_second, std::slice::from_ref(&crasher));
    let crasher_record = the_record_of(state_directory.path(), &crasher);
    assert_eq!(crasher_record.runtime_crashes_in_a_row_implicating_it, 2);
    let failed_because = crasher_record
        .failed_because
        .expect("the crasher is failed");
    assert!(
        failed_because.contains("last 2 crashes in a row"),
        "{failed_because}"
    );
    assert!(failed_because.contains("SIGSEGV"), "{failed_because}");
    let steady_record = the_record_of(state_directory.path(), &steady);
    assert_eq!(steady_record.runtime_crashes_in_a_row_implicating_it, 0);
    assert!(!steady_record.is_failed());
    assert_eq!(
        runner
            .list_open_projects()
            .into_iter()
            .map(|listing| (
                listing.project_id,
                listing.state,
                listing.failed_because.is_some()
            ))
            .collect::<Vec<_>>(),
        {
            let mut listed = vec![
                (crasher, OpenProjectListingState::Failed, true),
                (steady, OpenProjectListingState::Running, false),
            ];
            listed.sort_by(|first, second| first.0.cmp(&second.0));
            listed
        }
    );
}

#[test]
#[serial]
fn a_clean_end_or_a_crash_pinned_elsewhere_between_two_crashes_resets_the_count() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    records_in(state_directory.path())
        .write(&a_record_of(&project, "crasher"))
        .unwrap();
    let crasher = project.project_id_of("crasher");
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let a_crash_pinned_on_no_project =
        HowThePreviousRuntimeRunEnded::Crashed(CrashOfThePreviousRuntimeRun {
            causes_by_implicated_project: BTreeMap::new(),
            causes_on_threads_no_project_owns: vec!["SIGSEGV".to_string()],
        });

    for previous_run_between_the_crashes in [
        HowThePreviousRuntimeRunEnded::Cleanly,
        a_crash_pinned_on(&["another-project"]),
        a_crash_pinned_on_no_project,
    ] {
        runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
            &a_crash_pinned_on(&[&crasher]),
        );
        runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
            &previous_run_between_the_crashes,
        );
        assert_eq!(
            the_record_of(state_directory.path(), &crasher).runtime_crashes_in_a_row_implicating_it,
            0,
            "{previous_run_between_the_crashes:?} did not reset the count"
        );
        let failed = runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
            &a_crash_pinned_on(&[&crasher]),
        );

        assert!(
            failed.is_empty(),
            "{previous_run_between_the_crashes:?}: {failed:?}"
        );
        assert!(!the_record_of(state_directory.path(), &crasher).is_failed());
        runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
            &HowThePreviousRuntimeRunEnded::Cleanly,
        );
    }
}

#[test]
#[serial]
fn a_project_failed_for_crashing_the_runtime_is_held_at_the_start_reading_none_of_its_node_code() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    project.write_the_graph_document(the_graph_of_a_comp_naming_a_type_not_described("crasher"));
    let crasher = project.project_id_of("crasher");
    let mut failed = a_record_of(&project, "crasher");
    failed.failed_because = Some("it crashed the runtime".to_string());
    failed.runtime_crashes_in_a_row_implicating_it = RUNTIME_CRASHES_IN_A_ROW_THAT_FAIL_A_PROJECT;
    records_in(state_directory.path()).write(&failed).unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
        &HowThePreviousRuntimeRunEnded::Cleanly,
    );
    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    assert_eq!(the_record_of(state_directory.path(), &crasher), failed);
    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::HeldFromItsDocument { project_id }] if *project_id == crasher
        ),
        "{reloads:?}"
    );
    let held = runner.loaded_project_of_the_id(&crasher).unwrap();
    assert!(held.is_held_from_its_document() && held.runtime_context.lock().is_none());
    assert_eq!(held.node_count(), 2);
    let source_type = MockOutputOnlyNode::Node::node_class_import_path();
    assert!(
        held.node_types_this_project_resolves()
            .placeholder_of_the_node_type_not_described(&source_type)
            .is_some(),
        "a native node is held as a placeholder too, its config never checked"
    );
    assert!(
        held.why_its_graph_as_held_keeps_this_comp_from_running()
            .is_some_and(|why| why.kind == ProjectFailureKind::NodeTypeNotDescribed
                && why.place == DiagnosticPlaceOnTheWire::Project
                && why.words.contains("none of its node code read")),
    );
    let listed = runner
        .list_open_projects()
        .into_iter()
        .find(|listed| listed.project_id == crasher)
        .unwrap();
    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert_eq!(
        listed.failed_because.as_deref(),
        Some(
            "it is held as its document is written, none of its node code read: it crashed the runtime"
        )
    );
}

#[test]
#[serial]
fn a_comp_that_crashed_the_runtime_even_held_from_its_document_is_not_loaded_at_the_start() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("crasher"));
    let crasher = project.project_id_of("crasher");
    let mut failed = a_record_of(&project, "crasher");
    failed.failed_because = Some("it crashed the runtime".to_string());
    failed.runtime_crashes_in_a_row_implicating_it = RUNTIME_CRASHES_IN_A_ROW_THAT_FAIL_A_PROJECT;
    records_in(state_directory.path()).write(&failed).unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
        &HowThePreviousRuntimeRunEnded::Crashed(CrashOfThePreviousRuntimeRun {
            causes_by_implicated_project: [(crasher.clone(), "SIGSEGV".to_string())].into(),
            ..CrashOfThePreviousRuntimeRun::default()
        }),
    );
    runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
        &HowThePreviousRuntimeRunEnded::Cleanly,
    );
    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    let recorded = the_record_of(state_directory.path(), &crasher);
    assert!(
        recorded.crashed_the_runtime_even_held_from_its_document(),
        "{recorded:?}"
    );
    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::SkippedAsFailed { project_id, .. }] if *project_id == crasher
        ),
        "{reloads:?}"
    );
    assert!(
        runner
            .loaded_project_of_the_id_when_loaded(&crasher)
            .is_none()
    );
}

#[test]
#[serial]
fn a_comp_failed_for_a_reason_other_than_crashes_is_held_from_its_document_at_the_start() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("refused"));
    let refused = project.project_id_of("refused");
    let mut failed = a_record_of(&project, "refused");
    failed.failed_because = Some("its start was refused".to_string());
    records_in(state_directory.path()).write(&failed).unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
        &HowThePreviousRuntimeRunEnded::Cleanly,
    );
    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    assert_eq!(the_record_of(state_directory.path(), &refused), failed);
    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::HeldFromItsDocument { project_id }] if *project_id == refused
        ),
        "{reloads:?}"
    );
    let held = runner.loaded_project_of_the_id(&refused).unwrap();
    assert!(held.is_held_from_its_document() && held.runtime_context.lock().is_none());
    let listed = runner
        .list_open_projects()
        .into_iter()
        .find(|listed| listed.project_id == refused)
        .unwrap();
    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert_eq!(
        listed.failed_because.as_deref(),
        Some("its start was refused")
    );
}

#[test]
#[serial]
fn a_project_failed_for_another_reason_that_keeps_crashing_the_runtime_is_failed_for_its_crashes() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    let refused = project.project_id_of("refused");
    let mut failed = a_record_of(&project, "refused");
    failed.failed_because = Some("its start was refused".to_string());
    failed.runtime_crashes_in_a_row_implicating_it =
        RUNTIME_CRASHES_IN_A_ROW_THAT_FAIL_A_PROJECT - 1;
    records_in(state_directory.path()).write(&failed).unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    let projects_failed = runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
        &HowThePreviousRuntimeRunEnded::Crashed(CrashOfThePreviousRuntimeRun {
            causes_by_implicated_project: [(refused.clone(), "SIGSEGV".to_string())].into(),
            ..CrashOfThePreviousRuntimeRun::default()
        }),
    );

    assert_eq!(projects_failed, vec![refused.clone()]);
    let recorded = the_record_of(state_directory.path(), &refused);
    assert!(
        recorded.is_failed_for_crashing_the_runtime(),
        "{recorded:?}"
    );
    assert!(
        recorded
            .failed_because
            .as_deref()
            .is_some_and(|failed_because| failed_because.contains("SIGSEGV")),
        "{recorded:?}"
    );
}

#[test]
#[serial]
fn a_recorded_project_whose_venv_is_gone_is_held_failed_at_the_start_naming_its_interpreter() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    records_in(state_directory.path())
        .write(&a_record_of(&project, "camera"))
        .unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::HeldFromItsDocument { project_id }] if *project_id == camera
        ),
        "{reloads:?}"
    );
    let failed_because = the_record_of(state_directory.path(), &camera)
        .failed_because
        .expect("the project is failed");
    assert!(
        failed_because.contains(&project.interpreter().display().to_string()),
        "{failed_because}"
    );
    assert!(failed_because.contains("re-load"), "{failed_because}");
    assert!(
        runner
            .loaded_project_of_the_id(&camera)
            .unwrap()
            .is_held_from_its_document()
    );
    let fresh_runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    assert!(matches!(
        fresh_runner
            .reload_every_recorded_project_not_closed_at_once()
            .as_slice(),
        [ProjectReloadAtTheStart::HeldFromItsDocument { .. }]
    ));
}

#[test]
#[serial]
fn the_reload_at_the_start_makes_a_gone_venv_once_for_a_project_of_two_comps() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    project.hold_the_projects(&["camera", "microphone"], &[]);
    let records = records_in(state_directory.path());
    records.write(&a_record_of(&project, "camera")).unwrap();
    let stub_uv = StubRuntimeUnitUv::making_the_venv_moved_aside_from(&project);
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    stub_uv.handed_to(&runner);

    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    assert!(
        reloads
            .iter()
            .all(|reload| matches!(reload, ProjectReloadAtTheStart::Reloaded { .. })),
        "{reloads:?}"
    );
    assert_eq!(reloads.len(), 1, "one project, one record: {reloads:?}");
    assert_eq!(stub_uv.runs(), ["sync"]);
}

/// A record of the comp `comp_name` of `project`, whose graph document it writes,
/// whose one node refuses an access nobody asked for unless its project may ask the user.
fn a_record_of_a_stream_whose_node_asks_for_a_capture_device(
    project: &ProjectWithGraphDocuments,
    comp_name: &str,
) -> ProjectRecord {
    project.write_the_graph_document(serde_json::json!({
        "project_id": comp_name,
        "nodes": [{
            "name": "camera",
            "type": MockSourceRefusingAnAccessNobodyAskedFor::Node::node_class_import_path().as_str(),
        }],
        "links": [],
    }));
    a_record_of(project, comp_name)
}

/// Mental revert: load the re-load's records as a start does, asking the
/// user, and the node sets up with its prompt up at login.
#[test]
#[serial]
fn the_reload_at_the_start_never_lets_a_node_ask_the_user_and_its_node_refuses_by_name() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    let camera = project.project_id_of("camera");
    records_in(state_directory.path())
        .write(&a_record_of_a_stream_whose_node_asks_for_a_capture_device(
            &project, "camera",
        ))
        .unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    runner.reload_every_recorded_project_not_closed_at_once();

    let reloaded = runner
        .loaded_project_of_the_id_when_loaded(&camera)
        .expect("the rest of the project re-loads");
    let refusal = reloaded
        .wait_until_every_node_is_running(PROJECT_ACTION_TEST_DEADLINE)
        .expect_err("the node may not ask, so its setup refuses")
        .to_string();
    assert!(
        refusal.contains(MOCK_REFUSAL_OF_AN_ACCESS_NOBODY_ASKED_FOR),
        "{refusal}"
    );
    let listing = runner
        .list_open_projects()
        .into_iter()
        .find(|listing| listing.project_id == camera)
        .expect("the re-loaded project is listed");
    assert_eq!(
        listing.capture_devices_whose_access_was_never_asked_for,
        vec![PrivacyGatedCaptureDevice::Camera],
        "the listing names the device the project waits on"
    );
}

#[test]
#[serial]
fn an_open_after_the_reload_lets_the_node_ask_the_user() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    let camera = project.project_id_of("camera");
    records_in(state_directory.path())
        .write(&a_record_of_a_stream_whose_node_asks_for_a_capture_device(
            &project, "camera",
        ))
        .unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    runner.reload_every_recorded_project_not_closed_at_once();

    let closed = runner.close_project(project.path()).unwrap();
    the_project_action_once_finished(&runner, &closed.action_id);
    let opened = runner
        .open_project(project_open_or_reload_request_of(project.path()))
        .expect("the closed project opens");
    the_project_action_once_finished(&runner, &opened.action_id);

    runner
        .loaded_project_of_the_id_when_loaded(&camera)
        .expect("the started project is loaded")
        .wait_until_every_node_is_running(PROJECT_ACTION_TEST_DEADLINE)
        .expect("a start someone asked for may ask the user, so the node sets up");
    let listing = runner
        .list_open_projects()
        .into_iter()
        .find(|listing| listing.project_id == camera)
        .expect("the started project is listed");
    assert!(
        listing
            .capture_devices_whose_access_was_never_asked_for
            .is_empty(),
        "a started project waits on no access: {listing:?}"
    );
}

#[test]
#[serial]
fn the_reload_at_the_start_holds_and_records_failed_in_uvs_words_a_project_whose_venv_uv_cannot_make()
 {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    records_in(state_directory.path())
        .write(&a_record_of(&project, "camera"))
        .unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let stub_uv = StubRuntimeUnitUv::failing_writing(UV_RESOLUTION_FAILURE);
    stub_uv.handed_to(&runner);

    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::HeldFromItsDocument { project_id }] if *project_id == camera
        ),
        "{reloads:?}"
    );
    let failed_because = the_record_of(state_directory.path(), &camera)
        .failed_because
        .expect("the project is failed");
    assert!(
        failed_because.contains(UV_RESOLUTION_FAILURE),
        "{failed_because}"
    );
    assert!(failed_because.contains("re-load"), "{failed_because}");
}

/// Mental revert: keep the venv failure on the record, and the comp re-loads held from its document
/// and failed even though its venv is made now.
#[test]
#[serial]
fn the_reload_at_the_start_makes_the_venv_of_a_project_failed_for_it_and_plays_it_once_made() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    let mut failed_for_its_venv = a_record_of(&project, "camera");
    failed_for_its_venv.fail_as(
        ProjectFailureKind::ProjectVenvNotMade,
        "an earlier run's uv could not make the venv".to_string(),
    );
    records_in(state_directory.path())
        .write(&failed_for_its_venv)
        .unwrap();
    let stub_uv = StubRuntimeUnitUv::making_the_venv_moved_aside_from(&project);
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    stub_uv.handed_to(&runner);

    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    assert_eq!(stub_uv.runs(), ["sync"], "the venv sync is tried again");
    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::Reloaded { project_id }] if *project_id == camera
        ),
        "{reloads:?}"
    );
    assert_eq!(
        the_record_of(state_directory.path(), &camera).failed_because,
        None,
        "the venv failure is forgotten once the venv is made"
    );
}
