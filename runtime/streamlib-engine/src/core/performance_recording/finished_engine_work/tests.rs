// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::{EngineWork, FinishedEngineWork};
use crate::core::context::{ProjectClock, ProjectClockSpec};
use crate::core::performance_recording::finished_events_awaiting_their_file::{
    FinishedEventOfARecording, FinishedEventsAwaitingTheirFile,
};
use crate::core::performance_recording::finished_graphics_passes::FinishedGraphicsPasses;
use crate::core::performance_recording::saved_performance_recordings::SavedPerformanceRecordings;
use crate::core::performance_recording::tests::{SliceOfAFile, slices_of_the_file_at, the_show};
use crate::core::performance_recording::{
    PerformanceRecordingsOfThisRuntime, QueueARecordedPassRanOn,
};
use crate::vulkan::rhi::device::host_waits_on_gpu_work::timed_as_a_host_wait;
use crate::vulkan::rhi::{naming_whose_work_this_thread_submits, recorded_as_a_shader_compile};

const A_MILLISECOND: Duration = Duration::from_millis(1);

/// The id of a recording of two nodes, "render" and "blur", and the slices of its file: for
/// "render" on tick 7 a wait on each of two threads at once and a shader compile, then a submission
/// carrying both nodes' work, after which "render" has two frames in flight.
fn a_recording_of_engine_work(
    recordings: &PerformanceRecordingsOfThisRuntime,
) -> (String, Vec<SliceOfAFile>) {
    let recorder = recordings.recorder_of_the_project("show");
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::real()));
    recorder.tell_the_helpers_reading(&project_clock);
    for node in ["render", "blur"] {
        recorder.row_of_the_node(&node.into(), None, node);
    }
    let render = || vec![("render".to_owned(), Some(7))];
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    std::thread::sleep(3 * A_MILLISECOND);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                recorder
                    .run_graphics_work_is_for("render", Some(7))
                    .expect("the project is recorded")
                    .record_engine_work(|| EngineWork::WaitOnTheGraphicsCard, 2 * A_MILLISECOND);
            });
        }
    });
    naming_whose_work_this_thread_submits(Some(&recorder), render, || {
        recorded_as_a_shader_compile(|| "paint".to_owned(), || std::thread::sleep(A_MILLISECOND));
        naming_whose_work_this_thread_submits(
            None,
            || vec![("render".to_owned(), Some(7)), ("blur".to_owned(), Some(6))],
            || {
                crate::vulkan::rhi::device::whose_work_a_queue_submission_carries::note_a_queue_submission(41, "shadows", Duration::ZERO)
            },
        );
    });
    recorder
        .run_graphics_work_is_for("render", Some(7))
        .expect("the project is recorded")
        .record_engine_work(|| EngineWork::FramesInFlight(2), Duration::ZERO);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    assert_eq!((saved.events_recorded, saved.events_lost), (6, 0));
    (started.recording_id, slices_of_the_file_at(&saved.path))
}

#[test]
fn engine_work_is_under_the_node_and_tick_it_was_done_for() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings =
        crate::core::performance_recording::tests::recordings_saved_in(state_directory.path());
    let (_, slices) = a_recording_of_engine_work(&recordings);
    let on = |track: &str| -> Vec<&SliceOfAFile> {
        slices
            .iter()
            .filter(|slice| slice.track_name == track)
            .collect()
    };

    let waits = on("waits on the graphics card");
    assert_eq!(waits.len(), 2);
    for wait in &waits {
        assert_eq!(wait.lasts_ns, 2 * A_MILLISECOND.as_nanos() as u64);
        assert_eq!(wait.under_the_track.as_deref(), Some("render"));
        assert_eq!(wait.fact("tick"), Some("7"));
    }
    let compiles = on("shader compiles");
    assert_eq!(compiles.len(), 1);
    assert_eq!(compiles[0].name, "paint");
    assert!(compiles[0].lasts_ns >= A_MILLISECOND.as_nanos() as u64);
    assert_eq!(
        on("submissions")
            .iter()
            .map(|submission| (
                submission.under_the_track.as_deref().unwrap(),
                submission.fact("tick").unwrap(),
                submission.fact("submission").unwrap(),
            ))
            .collect::<Vec<_>>(),
        [("render", "7", "41"), ("blur", "6", "41")],
        "one submission names each node and tick it carries"
    );
    assert_eq!(on("frames in flight")[0].name, "2");
}

#[test]
fn a_thread_that_names_no_node_records_nothing() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings =
        crate::core::performance_recording::tests::recordings_saved_in(state_directory.path());
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    recorded_as_a_shader_compile(|| "paint".to_owned(), || ());
    assert_eq!(
        recordings
            .stop_the_recording(&started.recording_id)
            .unwrap()
            .events_recorded,
        0
    );
}

#[test]
fn a_wait_on_the_graphics_card_is_inside_the_run_it_was_made_in_and_none_is_taken_once_it_ends() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings =
        crate::core::performance_recording::tests::recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::real()));
    let row = recorder.row_of_the_node(&"render".into(), None, "render");
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    let wait = || timed_as_a_host_wait(|| std::thread::sleep(A_MILLISECOND));
    let slices = naming_whose_work_this_thread_submits(
        Some(&recorder),
        || vec![("render".to_owned(), None)],
        || {
            recorder.record_a_run_of_the_node(Some(row), &project_clock, wait);
            let saved = recordings
                .stop_the_recording(&started.recording_id)
                .unwrap();
            wait();
            assert_eq!(saved.events_recorded, 2);
            slices_of_the_file_at(&saved.path)
        },
    );
    let the_one_on = |track: &str| {
        slices
            .iter()
            .find(|slice| slice.track_name == track)
            .unwrap()
    };
    let (run, wait) = (
        the_one_on("render"),
        the_one_on("waits on the graphics card"),
    );
    assert!(run.began_at_ns <= wait.began_at_ns, "{run:?} {wait:?}");
    assert!(
        wait.began_at_ns + wait.lasts_ns <= run.began_at_ns + run.lasts_ns,
        "{run:?} {wait:?}"
    );
}

#[test]
fn engine_work_is_refused_once_its_recording_ended_and_graphics_passes_are_not() {
    let finished_events = FinishedEventsAwaitingTheirFile::holding_at_most(4, 0);
    let recordings = PerformanceRecordingsOfThisRuntime::default();
    let row = recordings.recorder_of_the_project("show").row_of_the_node(
        &"render".into(),
        None,
        "render",
    );
    let engine_work = || {
        FinishedEventOfARecording::EngineWork(Box::new(FinishedEngineWork::finished_now(
            row,
            None,
            EngineWork::WaitOnTheGraphicsCard,
            Duration::ZERO,
        )))
    };
    finished_events.hold(engine_work());
    finished_events.end_once_the_submissions_on_the_card_are_read(Duration::ZERO);
    finished_events.hold(engine_work());
    finished_events.hold(FinishedEventOfARecording::GraphicsPasses(Box::new(
        FinishedGraphicsPasses {
            row,
            queue: QueueARecordedPassRanOn::Graphics,
            tick: None,
            passes: Vec::new(),
            clocks_off_by_at_most_ns: 0,
        },
    )));
    let held: Vec<_> = std::iter::from_fn(|| finished_events.take_the_oldest()).collect();
    assert!(
        matches!(
            held[..],
            [
                FinishedEventOfARecording::EngineWork(_),
                FinishedEventOfARecording::GraphicsPasses(_)
            ]
        ),
        "{held:?}"
    );
}

#[test]
#[ignore = "reads a recording with Perfetto's trace_processor_shell, which TATOLAB_TRACE_PROCESSOR_SHELL names"]
fn engine_work_is_read_whole_in_perfettos_reader() {
    let trace_processor =
        PathBuf::from(std::env::var_os("TATOLAB_TRACE_PROCESSOR_SHELL").expect("names a program"));
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = PerformanceRecordingsOfThisRuntime::default();
    recordings
        .save_each_in(state_directory.path().to_path_buf(), Ok(trace_processor))
        .unwrap();
    let (recording, _) = a_recording_of_engine_work(&recordings);
    let saved = recordings.saved().unwrap();
    let copy = state_directory.path().join("copy.pftrace");
    saved.export(&recording, &copy).unwrap();
    let imported = saved.import(&copy, None).unwrap().recording.recording_id;
    for recording in [&recording, &imported] {
        its_engine_work_is_read_whole(&saved, recording);
    }
}

fn its_engine_work_is_read_whole(saved: &SavedPerformanceRecordings, recording: &str) {
    let answered =
        |sql: &str| serde_json::to_value(saved.query(recording, sql, None).unwrap().rows).unwrap();
    assert_eq!(
        answered(
            "SELECT count(*) FROM stats WHERE severity IN ('error', 'data_loss') AND value > 0"
        ),
        serde_json::json!([[0]])
    );
    assert_eq!(
        answered(
            "SELECT node_track.name, track.name, count(*) FROM slice \
             JOIN track ON slice.track_id = track.id \
             JOIN track AS node_track ON track.parent_id = node_track.id \
             WHERE slice.dur >= 0 GROUP BY 1, 2 ORDER BY 1, 2"
        ),
        serde_json::json!([
            ["blur", "submissions", 1],
            ["render", "shader compiles", 1],
            ["render", "submissions", 1],
            ["render", "waits on the graphics card", 2],
        ])
    );
    assert_eq!(
        answered(
            "SELECT track.name, CAST(counter.value AS INT) FROM counter \
             JOIN track ON counter.track_id = track.id"
        ),
        serde_json::json!([["frames in flight", 2]])
    );
    assert!(
        saved
            .runs_recorded(recording, None, None, None)
            .unwrap()
            .runs
            .is_empty(),
        "none of it is a run"
    );
}
