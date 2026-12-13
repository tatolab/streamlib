// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

#[test]
#[serial]
fn an_action_whose_body_panics_is_recorded_failed_and_its_projects_next_action_runs() {
    let runner = a_runner_recording_its_projects_in(None);
    let project = a_temporary_directory_at_owner_only_mode().unwrap();
    let queue_of_each_project = &runner.project_actions.project_action_queue_of_each_project;
    let an_action_of_the_project = |action_id: &str| ProjectLifecycleAction {
        action_id: action_id.to_string(),
        project_directory: project.path().to_path_buf(),
        kind: ProjectLifecycleActionKind::Load,
        state: ProjectLifecycleActionState::Queued,
        step: None,
        venv_sync: None,
        comps: Vec::new(),
        failed_because: None,
    };
    let panicking = queue_of_each_project.queue_the_project_action(
        an_action_of_the_project("test-1"),
        Box::new(|_: &Runner| panic!("a body panicking on purpose")),
        &runner.tokio_handle(),
    );
    let after_it = queue_of_each_project.queue_the_project_action(
        an_action_of_the_project("test-2"),
        Box::new(|runner: &Runner| {
            runner
                .project_actions
                .project_action_queue_of_each_project
                .change_the_held_project_action("test-2", |action| {
                    action.state = ProjectLifecycleActionState::Done
                });
        }),
        &runner.tokio_handle(),
    );

    let after_it_finished = the_project_action_once_finished(&runner, &after_it.action_id);
    let panicked = runner
        .describe_project_action(&panicking.action_id)
        .unwrap();

    assert_eq!(after_it_finished.state, ProjectLifecycleActionState::Done);
    assert_eq!(
        panicked.state,
        ProjectLifecycleActionState::Failed,
        "{panicked:?}"
    );
    assert_eq!(
        panicked.failed_because.as_deref(),
        Some("the action panicked")
    );
}

#[test]
#[serial]
fn one_projects_actions_run_in_order_while_another_projects_run_beside_them() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let waiting_on_its_venv =
        ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let (stub_uv, gate) = a_uv_making_the_venv_once_released(&waiting_on_its_venv);
    stub_uv.handed_to(&runner);
    let beside_it = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("preview"));

    let first = runner
        .open_project(project_open_or_reload_request_of(
            waiting_on_its_venv.path(),
        ))
        .unwrap();
    let second = runner
        .reload_project(project_open_or_reload_request_of(
            waiting_on_its_venv.path(),
        ))
        .unwrap();
    the_project_action_once(&runner, &first.action_id, |action| {
        action.step == Some(ProjectLifecycleActionStep::MakingTheVenv)
    });
    let other_project = runner
        .open_project(project_open_or_reload_request_of(beside_it.path()))
        .unwrap();
    let other_project_done = the_project_action_once_finished(&runner, &other_project.action_id);

    assert_eq!(
        other_project_done.state,
        ProjectLifecycleActionState::Done,
        "{other_project_done:?}"
    );
    assert_eq!(
        runner
            .describe_project_action(&first.action_id)
            .unwrap()
            .state,
        ProjectLifecycleActionState::InProgress,
        "another project's queue never waits on this one's venv"
    );
    assert_eq!(
        runner
            .describe_project_action(&second.action_id)
            .unwrap()
            .state,
        ProjectLifecycleActionState::Queued,
        "a project's second action waits for its first"
    );
    assert_ne!(first.action_id, second.action_id);
    let preparing_while_the_first_makes_the_venv: Vec<_> = runner
        .list_open_projects()
        .into_iter()
        .filter(|listing| listing.state == OpenProjectListingState::Preparing)
        .map(|listing| listing.project_action_under_way)
        .collect();
    assert_eq!(
        preparing_while_the_first_makes_the_venv,
        [Some(ProjectActionWorkingOnAComp {
            action_id: first.action_id.clone(),
            step: Some(ProjectLifecycleActionStep::MakingTheVenv),
        })],
        "the project shows the action running on it, never the one queued behind it"
    );

    std::fs::write(&gate, "").unwrap();
    let second_done = the_project_action_once_finished(&runner, &second.action_id);

    assert_eq!(
        second_done.state,
        ProjectLifecycleActionState::Done,
        "{second_done:?}"
    );
    assert_eq!(
        runner
            .describe_project_action(&first.action_id)
            .unwrap()
            .state,
        ProjectLifecycleActionState::Done
    );
    assert_eq!(
        runner.ids_of_the_loaded_projects(),
        [
            waiting_on_its_venv.project_id_of("camera"),
            beside_it.project_id_of("preview")
        ]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
    );
}

#[test]
#[serial]
fn an_action_never_held_is_refused_naming_it() {
    let runner = a_runner_recording_its_projects_in(None);

    assert!(
        refusal_of(runner.describe_project_action("Rgone-7"))
            .contains("the project action `Rgone-7` is not held")
    );
}

#[test]
#[serial]
fn a_queued_close_canceled_takes_its_mark_off_and_a_load_canceled_in_its_venv_leaves_none() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_recorded_project_loaded_without_its_start(
        &runner,
        state_directory.path(),
        &a_record_of(&project, "camera"),
    );
    let (stub_uv, _gate_never_released) = a_uv_making_the_venv_once_released(&project);
    stub_uv.handed_to(&runner);
    let load = runner
        .reload_project(project_open_or_reload_request_of(project.path()))
        .unwrap();
    the_project_action_once(&runner, &load.action_id, |action| {
        action.step == Some(ProjectLifecycleActionStep::MakingTheVenv)
    });
    let close = runner.close_project(project.path()).unwrap();

    let close_canceled = runner.cancel_project_action(&close.action_id).unwrap();
    let load_asked_to_cancel = runner.cancel_project_action(&load.action_id).unwrap();
    let load_canceled = the_project_action_once_finished(&runner, &load.action_id);

    assert_eq!(close_canceled.state, ProjectLifecycleActionState::Canceled);
    assert!(the_pending_project_actions_on(state_directory.path(), &camera).is_empty());
    assert_eq!(
        load_asked_to_cancel.state,
        ProjectLifecycleActionState::InProgress
    );
    assert_eq!(
        load_canceled.state,
        ProjectLifecycleActionState::Canceled,
        "{load_canceled:?}"
    );
    assert_eq!(load_canceled.failed_because, None);
    assert!(!project.path().join(".venv").exists());
    assert_eq!(
        runner.ids_of_the_loaded_projects(),
        std::slice::from_ref(&camera)
    );
    assert!(!the_record_of(state_directory.path(), &camera).closed);
    assert!(
        refusal_of(runner.cancel_project_action(&load.action_id)).contains("is already canceled")
    );
    assert!(refusal_of(runner.cancel_project_action("R-never")).contains("is not held"));
    let follow_on = runner.close_project(project.path()).unwrap();
    assert_eq!(
        the_project_action_once_finished(&runner, &follow_on.action_id).state,
        ProjectLifecycleActionState::Done
    );
}

#[test]
fn a_running_close_or_removal_refuses_its_cancel_and_a_running_load_takes_it() {
    let running_of = |kind: ProjectLifecycleActionKind| ProjectLifecycleAction {
        action_id: "R-1".to_string(),
        project_directory: PathBuf::from("/srv/desk"),
        kind,
        state: ProjectLifecycleActionState::InProgress,
        step: None,
        venv_sync: None,
        comps: Vec::new(),
        failed_because: None,
    };

    for unload in [
        ProjectLifecycleActionKind::Close,
        ProjectLifecycleActionKind::Remove,
    ] {
        let refusal = refusal_of(refuse_the_cancel_of_a_running_unload(&running_of(unload)));
        assert!(refusal.contains("cannot be cut short"), "{refusal}");
    }
    for load in [
        ProjectLifecycleActionKind::Load,
        ProjectLifecycleActionKind::ReloadAtStart,
    ] {
        assert!(refuse_the_cancel_of_a_running_unload(&running_of(load)).is_ok());
    }
}

#[test]
#[serial]
fn a_fresh_runtime_finishes_the_marks_a_crash_left_in_order_before_it_queues_its_reloads() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    // Each its own project, one record each.
    let [project, mic_project, preview_project] =
        [(); 3].map(|()| ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera")));
    let records = records_in(state_directory.path());
    mic_project.hold_the_projects(&["mic"], &[]);
    let running = a_record_of(&project, "camera");
    let mut closed = a_record_of(&mic_project, "mic");
    closed.queue_the_pending_project_action("R-3", PendingProjectActionKind::Close);
    let mut removed = a_record_of(&preview_project, "preview");
    removed.queue_the_pending_project_action("R-4", PendingProjectActionKind::Close);
    removed.queue_the_pending_project_action("R-5", PendingProjectActionKind::Remove);
    for record in [&running, &closed, &removed] {
        records.write(record).unwrap();
    }
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    runner.finish_the_pending_project_actions_a_crash_left();
    let reloads = runner.queue_the_reload_of_every_project_at_the_start();

    assert_eq!(reloads.len(), 1, "one re-load per project: {reloads:?}");
    assert!(the_current_record_in(state_directory.path(), &removed.project_id).is_none());
    let mic = the_record_of(state_directory.path(), &closed.project_id);
    assert!(
        mic.closed && mic.pending_project_actions.is_empty(),
        "{mic:?}"
    );
    let reload = the_project_action_once_finished(&runner, &reloads[0].action_id);
    assert_eq!(reload.kind, ProjectLifecycleActionKind::ReloadAtStart);
    assert_eq!(
        reload.state,
        ProjectLifecycleActionState::Done,
        "{reload:?}"
    );
    assert_eq!(
        reload
            .comps
            .iter()
            .map(|loaded_project| (loaded_project.project_id.clone(), loaded_project.state))
            .collect::<Vec<_>>(),
        [(
            running.project_id.clone(),
            Some(OpenProjectListingState::Running)
        )]
    );
    assert!(
        the_record_of(state_directory.path(), &running.project_id)
            .pending_project_actions
            .is_empty()
    );
    assert_eq!(runner.ids_of_the_loaded_projects(), [running.project_id]);
}
