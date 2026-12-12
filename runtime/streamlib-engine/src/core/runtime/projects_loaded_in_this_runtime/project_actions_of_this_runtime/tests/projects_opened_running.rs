// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project opened running, and how the runtime's next start brings it back.

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

/// A project left open when the runtime ends is loaded running at its next start.
///
/// Mental-revert: an open that records its projects closed leaves them unloaded at the next start.
#[test]
#[serial]
fn a_project_open_when_the_runtime_ended_is_loaded_running_at_its_next_start() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    drop(runner);

    let restarted = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let reloads: Vec<(&str, String)> = restarted
        .reload_every_recorded_project_not_closed_at_once()
        .into_iter()
        .map(|reload| match reload {
            ProjectReloadAtTheStart::Reloaded { project_id } => ("reloaded", project_id),
            other => ("not started", format!("{other:?}")),
        })
        .collect();

    assert_eq!(reloads, [("reloaded", camera.clone())]);
    let reloaded = restarted.loaded_project_of_the_id(&camera).unwrap();
    assert!(!reloaded.is_held_from_its_document() && reloaded.runtime_context.lock().is_some());
    assert_eq!(
        restarted.list_open_projects()[0].state,
        OpenProjectListingState::Running
    );
}

/// A project whose time is held lists running and held, is recorded held, and is loaded with
/// its time held at the runtime's next start until it is released.
///
/// Mental-revert: a hold kept only on the clock the project runs on now loads it running free
/// at the next start.
#[test]
#[serial]
fn a_held_project_time_is_listed_and_kept_across_the_runtimes_restart_until_released() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let the_clock_of = |runner: &Runner| {
        Arc::clone(
            &runner
                .loaded_project_of_the_id(&camera)
                .unwrap()
                .runtime_context_while_started()
                .expect("the project is started")
                .project_clock,
        )
    };

    runner
        .set_project_time_held(&camera, true)
        .expect("an open project's time is held");

    assert!(the_clock_of(&runner).is_held());
    let listed = runner.list_open_projects();
    assert_eq!(
        (listed[0].state, listed[0].project_time_held),
        (OpenProjectListingState::Running, true)
    );
    assert!(the_record_of(state_directory.path(), &camera).project_time_held);
    drop(runner);

    let restarted = a_runner_recording_its_projects_in(Some(state_directory.path()));
    restarted.reload_every_recorded_project_not_closed_at_once();
    assert!(the_clock_of(&restarted).is_held());
    assert!(restarted.list_open_projects()[0].project_time_held);

    restarted
        .set_project_time_held(&camera, false)
        .expect("a held project's time is released");
    assert!(!the_clock_of(&restarted).is_held());
    assert!(!restarted.list_open_projects()[0].project_time_held);
    assert!(!the_record_of(state_directory.path(), &camera).project_time_held);
}

/// Holds and releases made at once from many threads leave the record, the listing and the
/// clock agreeing on whichever landed last.
///
/// Mental-revert: a record written apart from the switch it records lets one call's record
/// land after another's clock change, so the next start loads the project otherwise than it
/// was listed.
#[test]
#[serial]
fn holds_and_releases_made_at_once_leave_the_record_and_the_clock_agreeing() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = Arc::new(a_runner_recording_its_projects_in(Some(
        state_directory.path(),
    )));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);

    let changers: Vec<_> = (0..8)
        .map(|changer| {
            let runner = Arc::clone(&runner);
            let camera = camera.clone();
            std::thread::spawn(move || {
                for change in 0..25 {
                    runner
                        .set_project_time_held(&camera, (changer + change) % 2 == 0)
                        .expect("an open project's time is held or released");
                }
            })
        })
        .collect();
    for changer in changers {
        changer.join().expect("every change lands");
    }

    let loaded = runner.loaded_project_of_the_id(&camera).unwrap();
    let held = loaded.project_time_is_held();
    assert_eq!(
        loaded
            .runtime_context_while_started()
            .expect("the project is started")
            .project_clock
            .is_held(),
        held
    );
    assert_eq!(runner.list_open_projects()[0].project_time_held, held);
    assert_eq!(
        the_record_of(state_directory.path(), &camera).project_time_held,
        held
    );
}

/// A hold is refused, changing nothing, for a project that is not loaded.
#[test]
#[serial]
fn holding_the_time_of_a_project_that_is_not_loaded_is_refused() {
    let runner = a_runner_recording_its_projects_in(None);
    let refusal = refusal_of(runner.set_project_time_held("nowhere", true));
    assert!(refusal.contains("`nowhere`"), "{refusal}");
}
