// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::{Arc, mpsc};
use std::time::Duration;

use crate::core::performance_recording::tests::{
    SliceOfAFile, recordings_saved_in, slices_of_the_file_at, the_show,
};
use crate::core::performance_recording::{
    PerformanceRecorderOfOneProject, PerformanceRecordingsOfThisRuntime,
};
use crate::core::test_support::a_temporary_directory_at_owner_only_mode;
use crate::vulkan::rhi::{
    build_beside_the_frames, naming_whose_work_this_thread_submits, recorded_as_a_shader_compile,
    wait_until_none_is_building,
};

const A_MOMENT: Duration = Duration::from_millis(3);

/// Build the shader `name` for the node "render" on a thread of its own, until what this answers
/// drops, once it began.
fn a_build_under_way(
    recorder: &Arc<PerformanceRecorderOfOneProject>,
    name: &'static str,
) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (until_dropped, dropped) = mpsc::channel::<()>();
    let (began, has_begun) = mpsc::channel();
    let recorder = Arc::clone(recorder);
    let building = std::thread::spawn(move || {
        naming_whose_work_this_thread_submits(
            Some(&recorder),
            || vec![("render".to_owned(), None)],
            || {
                recorded_as_a_shader_compile(
                    || name.to_owned(),
                    || {
                        began.send(()).unwrap();
                        let _ = dropped.recv();
                    },
                );
            },
        );
    });
    has_begun.recv().unwrap();
    (until_dropped, building)
}

fn a_recording_begun(recordings: &PerformanceRecordingsOfThisRuntime) -> String {
    recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap()
        .recording_id
}

fn builds_of(
    recordings: &PerformanceRecordingsOfThisRuntime,
    recording: &str,
) -> Vec<SliceOfAFile> {
    let saved = recordings.stop_the_recording(recording).unwrap();
    assert_eq!(saved.events_lost, 0);
    let mut builds = slices_of_the_file_at(&saved.path);
    builds.retain(|slice| slice.track_name == "shader compiles");
    builds.sort_by(|one, other| one.name.cmp(&other.name));
    builds
}

/// Fail-without-fix: a shader asked for before a recording began was in none of it, though it was
/// being built all through it.
#[test]
fn a_build_under_way_as_a_recording_begins_or_ends_is_in_it_up_to_there() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    recorder.row_of_the_node(&"render".into(), None, "render");
    let (before, built_before) = a_build_under_way(&recorder, "a, before");
    let (throughout, built_throughout) = a_build_under_way(&recorder, "b, throughout");
    std::thread::sleep(A_MOMENT);
    let first = a_recording_begun(&recordings);
    std::thread::sleep(A_MOMENT);
    drop(before);
    built_before.join().unwrap();
    let (after, built_after) = a_build_under_way(&recorder, "c, after");
    std::thread::sleep(A_MOMENT);

    let [before, whole, unfinished] = &builds_of(&recordings, &first)[..] else {
        panic!("the three builds are recorded, once each");
    };
    let moment_ns = A_MOMENT.as_nanos() as u64;
    for (build, name, began_before, is_unfinished) in [
        (before, "a, before", true, None),
        (whole, "b, throughout", true, Some("1")),
        (unfinished, "c, after", false, Some("1")),
    ] {
        assert_eq!(build.name, name);
        assert_eq!(build.under_the_track.as_deref(), Some("render"));
        assert_eq!(build.fact("unfinished"), is_unfinished, "{build:?}");
        assert!(build.lasts_ns >= moment_ns, "{build:?}");
        let before_ns = build
            .fact("began_before_the_recording_ns")
            .map(|before_ns| before_ns.parse::<u64>().unwrap());
        assert_eq!(before_ns.is_some(), began_before, "{build:?}");
        assert!(before_ns.is_none_or(|before_ns| before_ns >= moment_ns));
        assert_eq!(build.began_at_ns == 0, began_before, "{build:?}");
    }

    let second = a_recording_begun(&recordings);
    drop((throughout, after));
    built_throughout.join().unwrap();
    built_after.join().unwrap();
    let in_the_next: Vec<_> = builds_of(&recordings, &second)
        .iter()
        .map(|build| (build.name.clone(), build.fact("unfinished").is_some()))
        .collect();
    assert_eq!(
        in_the_next,
        [
            ("b, throughout".to_owned(), false),
            ("c, after".to_owned(), false)
        ]
    );
}

/// Fail-without-fix: a pipeline built beside the frames was no node's, so no recording had it.
#[test]
fn a_build_handed_to_another_thread_is_the_same_nodes() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    recorder.row_of_the_node(&"render".into(), None, "render");
    let recording = a_recording_begun(&recordings);
    naming_whose_work_this_thread_submits(
        Some(&recorder),
        // Two ticks of one node, as where their commands are submitted together.
        || {
            vec![
                ("render".to_owned(), Some(7)),
                ("render".to_owned(), Some(8)),
            ]
        },
        || {
            build_beside_the_frames(|| {
                recorded_as_a_shader_compile(|| "pipeline of glow".to_owned(), || ());
            });
        },
    );
    wait_until_none_is_building();
    let builds = builds_of(&recordings, &recording);
    assert_eq!(builds.len(), 1);
    assert_eq!(builds[0].under_the_track.as_deref(), Some("render"));
}
