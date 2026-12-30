// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

use super::super::tests::{SliceOfAFile, recordings_saved_in, slices_of_the_file_at, the_show};
use super::super::this_thread_runs_the_node_of;
use super::*;
use crate::core::logging::one_project_log_file_written_on_a_test_thread::OneProjectLogFileWrittenOnThisTestThread;
use crate::core::logging::{
    LogRecord, StreamlibLoggingConfig, carrying_this_threads_project_log_route_entry,
    push_polyglot_record,
};

fn an_agent() -> ProjectTransactionAuthor {
    ProjectTransactionAuthor {
        kind: ProjectTransactionAuthorKind::Agent,
        name: "claude".to_owned(),
        request: None,
    }
}

/// The slices of a recording during which `happens` ran, handed the project's recorder.
fn slices_of_a_recording_while(
    happens: impl FnOnce(&Arc<PerformanceRecorderOfOneProject>),
) -> Vec<SliceOfAFile> {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, |_| None)
        .unwrap();
    happens(&recorder);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    assert_eq!(saved.events_lost, 0);
    slices_of_the_file_at(&saved.path)
}

fn the_one_named<'a>(slices: &'a [SliceOfAFile], name: &str) -> &'a SliceOfAFile {
    let named: Vec<_> = slices.iter().filter(|slice| slice.name == name).collect();
    assert_eq!(named.len(), 1, "{name}: {slices:?}");
    named[0]
}

/// Fail-without-fix: a recording holds no line of the project's log, so what a node said as it ran
/// late is found by comparing two files by hand.
#[test]
#[serial_test::serial]
fn a_line_logged_is_on_the_rows_of_the_node_it_names_or_that_its_thread_runs() {
    unsafe { std::env::set_var("RUST_LOG", "info") };
    let project_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let logging = OneProjectLogFileWrittenOnThisTestThread::install(
        StreamlibLoggingConfig::for_runtime("test"),
        "Rmoments",
        project_directory.path(),
    );
    let slices = slices_of_a_recording_while(|recorder| {
        logging
            .log_route_entry()
            .record_its_lines_with(Arc::clone(recorder));
        recorder.row_of_the_node(&"camera-1".into(), None, "camera");
        let blur = recorder.row_of_the_node(&"blur-1".into(), None, "blur");
        tracing::info!("no node said this");
        tracing::warn!(node_run_id = "camera-1", "the camera skipped a frame");
        let log_route_entry = Arc::clone(logging.log_route_entry());
        let the_pathway = tracing::dispatcher::get_default(Clone::clone);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                this_thread_runs_the_node_of(Arc::clone(recorder), blur);
                tracing::dispatcher::with_default(&the_pathway, || {
                    log_route_entry.run_entered(|| {
                        tracing::error!("the blur is late");
                        let of_a_thread_of_its_own =
                            carrying_this_threads_project_log_route_entry(|| {
                                tracing::error!("the blur's reader is late");
                            });
                        let the_pathway = the_pathway.clone();
                        std::thread::spawn(move || {
                            tracing::dispatcher::with_default(&the_pathway, of_a_thread_of_its_own);
                        })
                        .join()
                        .unwrap();
                    });
                });
            });
        });
    });
    logging.finish();

    let of_no_node = the_one_named(&slices, "no node said this");
    assert_eq!(of_no_node.track_name, "log lines");
    assert_eq!(
        of_no_node.under_the_track.as_deref(),
        Some("of the project")
    );
    for (line, node, level) in [
        ("the camera skipped a frame", "camera", "warn"),
        ("the blur is late", "blur", "error"),
        ("the blur's reader is late", "blur", "error"),
    ] {
        let line = the_one_named(&slices, line);
        assert_eq!(line.track_name, "log lines");
        assert_eq!(line.under_the_track.as_deref(), Some(node));
        assert_eq!(line.fact("level"), Some(level));
        assert_eq!(line.fact("target"), Some(module_path!()));
    }
}

#[test]
#[serial_test::serial]
fn a_line_a_helper_sent_is_at_the_time_it_was_logged() {
    let project_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let logging = OneProjectLogFileWrittenOnThisTestThread::install(
        StreamlibLoggingConfig::for_runtime("test"),
        "Rmoments",
        project_directory.path(),
    );
    let line = |message: &str, emitted_at_monotonic_ns| LogRecord {
        host_ts: 0,
        emitted_at_monotonic_ns,
        level: LogLevel::Info,
        target: "streamlib::polyglot::python".to_owned(),
        message: message.to_owned(),
        pipeline_id: None,
        node_run_id: Some("detector-1".to_owned()),
        rhi_op: None,
        intercepted: false,
        channel: None,
        attrs: std::collections::BTreeMap::new(),
        source: None,
        source_ts: None,
        source_seq: None,
        project_log_route_entry: None,
    };
    let slices = slices_of_a_recording_while(|recorder| {
        logging
            .log_route_entry()
            .record_its_lines_with(Arc::clone(recorder));
        recorder.row_of_the_node(&"detector-1".into(), None, "detector");
        let said_at_ns = MediaClock::now().as_nanos() as u64;
        push_polyglot_record(line("said first, received second", said_at_ns));
        push_polyglot_record(line("said second, received first", said_at_ns + 5_000));
    });
    logging.finish();

    let first = the_one_named(&slices, "said first, received second");
    assert_eq!(first.under_the_track.as_deref(), Some("detector"));
    assert_eq!(
        the_one_named(&slices, "said second, received first").began_at_ns - first.began_at_ns,
        5_000
    );
}

/// Fail-without-fix: a slow stretch a change to the project made says nothing of the change.
#[test]
fn an_edit_names_who_made_it_and_when() {
    let slices = slices_of_a_recording_while(|recorder| {
        let took_effect_at = Instant::now();
        recorder.record_an_edit("rename node blur", &an_agent(), took_effect_at);
        std::thread::sleep(Duration::from_millis(1));
        recorder.record_an_edit(
            "rename node glow",
            &ProjectTransactionAuthor {
                kind: ProjectTransactionAuthorKind::Person,
                name: "Ada".repeat(1_000),
                request: None,
            },
            Instant::now(),
        );
    });

    let edit = the_one_named(&slices, "rename node blur");
    assert_eq!(edit.track_name, "edits");
    assert_eq!(edit.under_the_track.as_deref(), Some("of the project"));
    assert_eq!(edit.fact("author"), Some("claude"));
    assert_eq!(edit.fact("author_kind"), Some("agent"));
    let later = the_one_named(&slices, "rename node glow");
    assert_eq!(later.fact("author_kind"), Some("person"));
    let author = later.fact("author").expect("who made it");
    assert!(
        author.starts_with("AdaAda") && author.len() < 300,
        "{author}"
    );
    assert!(edit.began_at_ns < later.began_at_ns);
}

/// Fail-without-fix: a marker added as a recording ends is answered as added, and is in no file.
#[test]
fn a_marker_is_answered_as_added_only_while_its_recording_takes_it() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, |_| None)
        .unwrap();
    let mark = |name: &str| recordings.add_a_marker_to(&started.recording_id, name, &an_agent());

    let marked = mark(" the blur turned on ").unwrap();
    assert_eq!(marked.name, "the blur turned on");
    assert!(mark(" ").unwrap_err().to_string().contains("not blank"));
    // As its thread does first of all once a recording ends, before it writes the last of it.
    recorder.hand_no_more_finished_runs();
    let refused = mark("too late").unwrap_err().to_string();
    assert!(refused.contains("ended already"), "{refused}");

    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    let slices = slices_of_the_file_at(&saved.path);
    let marker = the_one_named(&slices, "the blur turned on");
    assert_eq!(marker.track_name, "markers");
    assert_eq!(marker.fact("author"), Some("claude"));
    assert_eq!(marker.began_at_ns, marked.after_ns);
    assert!(slices.iter().all(|slice| slice.name != "too late"));
}

#[test]
fn an_edit_that_took_effect_before_the_recording_began_is_none_of_it() {
    let long_ago = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .expect("the machine has run for a second");
    let slices = slices_of_a_recording_while(|recorder| {
        recorder.record_an_edit("rename node blur", &an_agent(), long_ago);
    });
    assert!(slices.iter().all(|slice| slice.track_name != "edits"));
}

#[test]
fn a_text_past_the_most_a_recording_holds_is_cut_between_letters() {
    let slices = slices_of_a_recording_while(|recorder| {
        recorder.record_an_edit(&"é".repeat(10_000), &an_agent(), Instant::now());
    });
    let edit = slices
        .iter()
        .find(|slice| slice.track_name == "edits")
        .expect("the edit is there");
    assert_eq!(
        edit.name,
        format!("{}…", "é".repeat(MOST_BYTES_OF_A_TEXT / 2))
    );
}
