// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project opened running: what a stop sent behind its open leaves, and how the runtime's
//! next start brings it back.

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

/// A queued open counts as a start: a stop sent while it waits is taken, and, queued behind the
/// open, leaves each stream it started held stopped.
///
/// Mental-revert: only a queued `start_playback` counting as a start drops the stop's marks on
/// records that read stopped.
#[test]
#[serial]
fn a_stop_sent_while_an_open_is_queued_is_taken() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_streams_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_stream_named("camera"));
    let camera = project.stream_id_of("camera");
    let mut closed_record = a_record_of(&project, "camera");
    closed_record.closed = true;
    closed_record.stopped = true;
    records_in(state_directory.path())
        .write(&closed_record)
        .expect("the record is written");
    let (stub_uv, gate) = a_uv_making_the_venv_once_released(&project);
    stub_uv.handed_to(&runner);

    let queued_open = runner
        .open_project(project_open_or_reload_request_of(project.path()))
        .unwrap();
    let queued_stop = runner
        .stop_playback(project.path())
        .expect("a stop behind a queued open is taken");
    std::fs::write(&gate, "").unwrap();
    let opened = the_stream_action_once_finished(&runner, &queued_open.action_id);
    let stopped = the_stream_action_once_finished(&runner, &queued_stop.action_id);

    assert_eq!(opened.state, StreamActionState::Done, "{opened:?}");
    assert_eq!(stopped.state, StreamActionState::Done, "{stopped:?}");
    assert_eq!(
        stopped
            .streams
            .iter()
            .map(|stream| stream.stream_id.as_str())
            .collect::<Vec<_>>(),
        [camera.as_str()],
        "{stopped:?}"
    );
    assert!(
        runner
            .loaded_stream_of_the_id(&camera)
            .unwrap()
            .is_held_stopped()
    );
    assert!(the_record_of(state_directory.path(), &camera).stopped);
}

/// A project left open when the runtime ends is loaded running at its next start, with no
/// `start_playback` sent to either runtime.
///
/// Mental-revert: an open that records its streams stopped re-loads them held stopped.
#[test]
#[serial]
fn a_project_open_when_the_runtime_ended_is_loaded_running_at_its_next_start() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_streams_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_stream_named("camera"));
    let camera = project.stream_id_of("camera");
    a_project_opened_on(&runner, &project);
    drop(runner);

    let restarted = a_runner_recording_its_streams_in(Some(state_directory.path()));
    let reloads: Vec<(&str, String)> = restarted
        .reload_every_recorded_stream_not_closed_at_once()
        .into_iter()
        .map(|reload| match reload {
            StreamReloadAtTheStart::Reloaded { stream_id } => ("reloaded", stream_id),
            other => ("not started", format!("{other:?}")),
        })
        .collect();

    assert_eq!(reloads, [("reloaded", camera.clone())]);
    let reloaded = restarted.loaded_stream_of_the_id(&camera).unwrap();
    assert!(!reloaded.is_held_stopped() && reloaded.runtime_context.lock().is_some());
    assert_eq!(
        restarted.list_streams()[0].state,
        StreamListingState::Running
    );
}

/// A stream whose time is held lists running and held, is recorded held, and is loaded with
/// its time held at the runtime's next start until it is released.
///
/// Mental-revert: a hold kept only on the clock the stream runs on now loads it running free
/// at the next start.
#[test]
#[serial]
fn a_held_stream_time_is_listed_and_kept_across_the_runtimes_restart_until_released() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_streams_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_stream_named("camera"));
    let camera = project.stream_id_of("camera");
    a_project_opened_on(&runner, &project);
    let the_clock_of = |runner: &Runner| {
        Arc::clone(
            &runner
                .loaded_stream_of_the_id(&camera)
                .unwrap()
                .runtime_context_while_started()
                .expect("the stream is started")
                .stream_clock,
        )
    };

    runner
        .set_stream_time_held(&camera, true)
        .expect("a loaded stream's time is held");

    assert!(the_clock_of(&runner).is_held());
    let listed = runner.list_streams();
    assert_eq!(
        (listed[0].state, listed[0].stream_time_held),
        (StreamListingState::Running, true)
    );
    assert!(the_record_of(state_directory.path(), &camera).stream_time_held);
    drop(runner);

    let restarted = a_runner_recording_its_streams_in(Some(state_directory.path()));
    restarted.reload_every_recorded_stream_not_closed_at_once();
    assert!(the_clock_of(&restarted).is_held());
    assert!(restarted.list_streams()[0].stream_time_held);

    restarted
        .set_stream_time_held(&camera, false)
        .expect("a held stream's time is released");
    assert!(!the_clock_of(&restarted).is_held());
    assert!(!restarted.list_streams()[0].stream_time_held);
    assert!(!the_record_of(state_directory.path(), &camera).stream_time_held);
}

/// Holds and releases made at once from many threads leave the record, the listing and the
/// clock agreeing on whichever landed last.
///
/// Mental-revert: a record written apart from the switch it records lets one call's record
/// land after another's clock change, so the next start loads the stream otherwise than it
/// was listed.
#[test]
#[serial]
fn holds_and_releases_made_at_once_leave_the_record_and_the_clock_agreeing() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = Arc::new(a_runner_recording_its_streams_in(Some(
        state_directory.path(),
    )));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_stream_named("camera"));
    let camera = project.stream_id_of("camera");
    a_project_opened_on(&runner, &project);

    let changers: Vec<_> = (0..8)
        .map(|changer| {
            let runner = Arc::clone(&runner);
            let camera = camera.clone();
            std::thread::spawn(move || {
                for change in 0..25 {
                    runner
                        .set_stream_time_held(&camera, (changer + change) % 2 == 0)
                        .expect("a loaded stream's time is held or released");
                }
            })
        })
        .collect();
    for changer in changers {
        changer.join().expect("every change lands");
    }

    let loaded = runner.loaded_stream_of_the_id(&camera).unwrap();
    let held = loaded.stream_time_is_held();
    assert_eq!(
        loaded
            .runtime_context_while_started()
            .expect("the stream is started")
            .stream_clock
            .is_held(),
        held
    );
    assert_eq!(runner.list_streams()[0].stream_time_held, held);
    assert_eq!(
        the_record_of(state_directory.path(), &camera).stream_time_held,
        held
    );
}

/// A hold is refused, changing nothing, for a stream that is not loaded.
#[test]
#[serial]
fn holding_the_time_of_a_stream_that_is_not_loaded_is_refused() {
    let runner = a_runner_recording_its_streams_in(None);
    let refusal = refusal_of(runner.set_stream_time_held("nowhere", true));
    assert!(refusal.contains("`nowhere`"), "{refusal}");
}
