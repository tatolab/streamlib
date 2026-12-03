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
            .is_held_from_its_document()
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
    assert!(!reloaded.is_held_from_its_document() && reloaded.runtime_context.lock().is_some());
    assert_eq!(
        restarted.list_streams()[0].state,
        StreamListingState::Running
    );
}
