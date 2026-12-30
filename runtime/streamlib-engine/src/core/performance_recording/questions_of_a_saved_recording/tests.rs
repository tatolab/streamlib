// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::test_support::a_temporary_directory_at_owner_only_mode;

const RECORDING: &str = "recording";

/// The recordings in a new directory holding one named [`RECORDING`], and a program standing in
/// for Perfetto's that runs `script`.
#[cfg(unix)]
fn recordings_asked_through(script: &str) -> (tempfile::TempDir, SavedPerformanceRecordings) {
    use std::os::unix::fs::PermissionsExt;
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let program = directory.path().join("trace_processor_shell");
    std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let recordings = recordings_in(directory.path(), Ok(program));
    (directory, recordings)
}

fn recordings_in(
    directory: &Path,
    trace_processor: TraceProcessorFound,
) -> SavedPerformanceRecordings {
    std::fs::write(directory.join(format!("{RECORDING}.pftrace")), "").unwrap();
    SavedPerformanceRecordings::in_the_directory(directory.to_path_buf(), trace_processor)
}

#[test]
fn a_question_that_cannot_be_asked_is_refused_saying_why() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_in(
        directory.path(),
        Err("the runtime unit carries no such program".to_owned()),
    );
    let refusal = |recording, sql, at_most| {
        recordings
            .query(recording, sql, at_most)
            .unwrap_err()
            .to_string()
    };

    assert!(refusal(RECORDING, "SELECT 1", None).contains("carries no such program"));
    assert!(refusal("absent", "SELECT 1", None).contains("absent"));
    assert!(refusal("../recording", "SELECT 1", None).contains("../recording"));
    assert!(refusal(RECORDING, "SELECT 1; SELECT 2", None).contains("not run"));
    for at_most in [0, MOST_ROWS_A_RECORDING_ANSWERS + 1] {
        assert!(refusal(RECORDING, "SELECT 1", Some(at_most)).contains("from 1 to 1000 rows"));
    }
}

/// The program is run beside the recording, handed its file's name and no environment.
#[cfg(unix)]
#[test]
fn a_program_that_answers_nothing_is_an_error_saying_what_it_said() {
    let (_directory, recordings) =
        recordings_asked_through("test -f recording.pftrace && echo \"$* HOME=$HOME\" >&2; exit 3");
    let failure = recordings
        .query(RECORDING, "SELECT 1", None)
        .unwrap_err()
        .to_string();
    assert!(
        failure.contains("server --quiet stdio recording.pftrace HOME="),
        "{failure}"
    );
    assert!(!failure.contains("HOME=/"), "{failure}");
}

#[cfg(unix)]
#[test]
fn a_recording_deleted_as_it_is_asked_is_answered_as_none() {
    let (_directory, recordings) = recordings_asked_through("/bin/rm recording.pftrace; exit 3");
    let failure = recordings
        .query(RECORDING, "SELECT 1", None)
        .unwrap_err()
        .to_string();
    assert!(!failure.contains("was not read"), "{failure}");
    assert!(failure.contains(RECORDING), "{failure}");
}

#[test]
fn a_nodes_name_is_a_text_in_the_query_whatever_it_holds() {
    assert_eq!(
        as_an_sql_text("it's ') OR (1").unwrap(),
        "'it''s '') OR (1'"
    );
    as_an_sql_text("null\0").unwrap_err();
}
