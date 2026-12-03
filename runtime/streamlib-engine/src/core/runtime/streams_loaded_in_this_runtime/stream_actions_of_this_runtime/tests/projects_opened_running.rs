// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project opened running, and how the runtime's next start brings it back.

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

/// A project left open when the runtime ends is loaded running at its next start.
///
/// Mental-revert: an open that records its streams closed leaves them unloaded at the next start.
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
