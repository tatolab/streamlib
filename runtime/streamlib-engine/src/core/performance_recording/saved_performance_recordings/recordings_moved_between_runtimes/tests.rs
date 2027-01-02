// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    PackageOfARecording, RecordingLimits, SavedRecordingOnTheWire, WhyARecordingEndedOnTheWire,
};

use super::super::tests::a_recording_made_of;
use super::super::{FORM_OF_A_RECORDING, InputValuesOfANodeAsARecordingBegan, WhatARecordingIsOf};
use crate::core::Error;
use crate::core::performance_recording::PerformanceRecordingsOfThisRuntime;
use crate::core::performance_recording::tests::{recordings_saved_in, the_show};
use crate::core::test_support::a_temporary_directory_at_owner_only_mode;

fn the_show_with_a_package_and_an_input_value() -> WhatARecordingIsOf {
    WhatARecordingIsOf {
        packages: Some(vec![PackageOfARecording {
            name: "tatolab-scene".to_owned(),
            version: "0.68.82".to_owned(),
            commit: None,
            changed_since_its_commit: false,
            folder: None,
        }]),
        nodes: vec![InputValuesOfANodeAsARecordingBegan {
            node_id: "1".to_owned(),
            node: "stream".to_owned(),
            input_values: json!({ "key": "a secret" }).as_object().unwrap().clone(),
        }],
        ..the_show("show")
    }
}

/// A runtime that saves its recordings in `directory`, and the recording it made of `is_of`.
fn a_runtime_with_a_recording_of(
    directory: &Path,
    is_of: WhatARecordingIsOf,
) -> (PerformanceRecordingsOfThisRuntime, SavedRecordingOnTheWire) {
    let recordings = recordings_saved_in(directory);
    let recording_id = a_recording_made_of(&recordings, is_of);
    let recording = recordings
        .saved()
        .unwrap()
        .one_as_it_stands(&recording_id)
        .unwrap();
    (recordings, recording)
}

/// Keep `value` as `fact` beside `recording`.
fn change_the_facts_beside(recording: &SavedRecordingOnTheWire, fact: &str, value: Value) {
    let path = recording.path.with_extension("recording.json");
    let mut facts: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    facts[fact] = value;
    std::fs::write(&path, facts.to_string()).unwrap();
}

/// `recording` with what an import gives anew as `like` has it.
fn with_what_an_import_gives_anew(
    recording: SavedRecordingOnTheWire,
    like: &SavedRecordingOnTheWire,
) -> SavedRecordingOnTheWire {
    SavedRecordingOnTheWire {
        recording_id: like.recording_id.clone(),
        name: like.name.clone(),
        is_kept: like.is_kept,
        path: like.path.clone(),
        bytes: like.bytes,
        ..recording
    }
}

#[test]
fn an_exported_recording_is_compared_in_another_runtime_with_all_but_its_input_values() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let in_it = |name: &str| state_directory.path().join(name);
    let (made_by, made) = a_runtime_with_a_recording_of(
        &in_it("first"),
        the_show_with_a_package_and_an_input_value(),
    );
    let exported = in_it("before the fix.pftrace");
    made_by
        .saved()
        .unwrap()
        .export(&made.recording_id, &exported)
        .unwrap();
    let in_the_file = std::fs::read(&exported).unwrap();
    assert!(
        !String::from_utf8_lossy(&in_the_file).contains("a secret"),
        "the input values stay with the runtime"
    );

    let (other, its_own) = a_runtime_with_a_recording_of(&in_it("second"), the_show("show"));
    let saved = other.saved().unwrap();
    let imported = saved.import(&exported, None).unwrap().recording;
    assert_ne!(imported.recording_id, made.recording_id);
    assert_eq!(imported.name, "before the fix");
    assert_eq!(
        std::fs::read(&imported.path).unwrap(),
        std::fs::read(&made.path).unwrap(),
        "what the export put first is kept beside it, so that the next export is of it alone"
    );
    assert_eq!(
        with_what_an_import_gives_anew(made.clone(), &imported),
        imported
    );
    assert_eq!(saved.list().unwrap().recordings.len(), 2);
    let compared = saved
        .comparison_of(&imported.recording_id, &its_own.recording_id, None)
        .unwrap();
    assert_eq!((&compared.a, &compared.b), (&imported, &its_own));
    assert_eq!(compared.input_values, None);
    assert_eq!(compared.packages_that_differ.unwrap().len(), 1);

    let exported_again = in_it("again.pftrace");
    saved
        .change(&imported.recording_id, Some("Renamed here"), None)
        .unwrap();
    saved
        .export(&imported.recording_id, &exported_again)
        .unwrap();
    let imported_again = saved
        .import(&exported_again, Some(" Again "))
        .unwrap()
        .recording;
    assert_eq!(imported_again.name, "Again");
    assert_eq!(
        with_what_an_import_gives_anew(made, &imported_again),
        imported_again
    );
}

/// Fail-without-fix: a file exported before exports held what was kept beside the recording could
/// not be compared with another.
#[test]
fn a_recordings_file_alone_is_imported_with_what_its_end_says() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let (_, made) = a_runtime_with_a_recording_of(
        &state_directory.path().join("first"),
        the_show_with_a_package_and_an_input_value(),
    );
    let other = recordings_saved_in(&state_directory.path().join("second"));
    let saved = other.saved().unwrap();
    let imported = saved.import(&made.path, None).unwrap().recording;
    let ended = imported.ended.as_ref().unwrap();
    let made_ended = made.ended.as_ref().unwrap();
    assert_eq!(
        (ended.events, ended.because, ended.recorded_for_ms),
        (
            made_ended.events,
            WhyARecordingEndedOnTheWire::Stopped,
            made_ended.recorded_for_ms
        )
    );
    assert!(imported.began_at_unix_ms.abs_diff(made.began_at_unix_ms) < 10_000);
    assert_eq!(
        SavedRecordingOnTheWire {
            packages: None,
            began_at_unix_ms: imported.began_at_unix_ms,
            ended: imported.ended.clone(),
            ..with_what_an_import_gives_anew(made, &imported)
        },
        imported
    );
    saved
        .comparison_of(&imported.recording_id, &imported.recording_id, None)
        .unwrap();
}

#[test]
fn a_recording_its_runtime_left_unended_is_imported_as_interrupted() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let (made_by, made) =
        a_runtime_with_a_recording_of(&state_directory.path().join("first"), the_show("show"));
    // As a runtime that was gone leaves it: no end kept, and its file stopping inside a packet.
    change_the_facts_beside(&made, "ended", Value::Null);
    let whole = std::fs::read(&made.path).unwrap();
    std::fs::write(&made.path, &whole[..whole.len() - 3]).unwrap();
    let exported = state_directory.path().join("left.pftrace");
    made_by
        .saved()
        .unwrap()
        .export(&made.recording_id, &exported)
        .unwrap();

    let other = recordings_saved_in(&state_directory.path().join("second"));
    let saved = other.saved().unwrap();
    let imported = saved.import(&exported, None).unwrap().recording;
    assert_eq!(
        imported.ended.as_ref().unwrap().because,
        WhyARecordingEndedOnTheWire::Interrupted
    );
    assert!(
        saved
            .comparison_of(&imported.recording_id, &imported.recording_id, None)
            .is_ok()
    );
}

#[test]
fn a_file_that_is_no_recording_to_read_here_is_refused_and_leaves_nothing() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let in_it = |name: &str| state_directory.path().join(name);
    let (made_by, made) = a_runtime_with_a_recording_of(&in_it("first"), the_show("show"));
    let recordings = recordings_saved_in(&in_it("second"));
    let saved = recordings.saved().unwrap();
    let written = |name: &str, bytes: &[u8]| -> PathBuf {
        std::fs::write(in_it(name), bytes).unwrap();
        in_it(name)
    };
    let export = |name: &str| {
        let saved = made_by.saved().unwrap();
        saved.export(&made.recording_id, &in_it(name)).unwrap();
    };
    export("whole.pftrace");
    let whole = std::fs::read(in_it("whole.pftrace")).unwrap();
    change_the_facts_beside(&made, "form", json!(FORM_OF_A_RECORDING + 1));
    export("newer.pftrace");
    for (from, name, words) in [
        (PathBuf::from("copy.pftrace"), None, "absolute path"),
        (in_it("none.pftrace"), None, "none.pftrace"),
        (in_it("first"), None, "no file"),
        (
            written("note.txt", b"not a recording"),
            None,
            "does not read",
        ),
        (
            written("empty.pftrace", b""),
            None,
            "what it is a recording of",
        ),
        (
            written("cut.pftrace", &whole[..whole.len() - 3]),
            None,
            "stops before the recording's end",
        ),
        (in_it("newer.pftrace"), None, "newer version"),
        (made.path.clone(), Some(" "), "not blank"),
    ] {
        let refusal = saved.import(&from, name).unwrap_err();
        assert!(
            matches!(refusal, Error::Configuration(_)) && refusal.to_string().contains(words),
            "{refusal}"
        );
    }
    assert_eq!(saved.list().unwrap().recordings, []);
    assert_eq!(std::fs::read_dir(in_it("second")).unwrap().count(), 0);
}

#[test]
fn an_import_past_the_limit_makes_room_and_is_not_deleted_for_it() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let (recordings, made) =
        a_runtime_with_a_recording_of(&state_directory.path().join("first"), the_show("show"));
    let saved = recordings.saved().unwrap();
    let exported = state_directory.path().join("copy.pftrace");
    saved.export(&made.recording_id, &exported).unwrap();
    saved
        .change_the_limits(|limits| RecordingLimits {
            most_bytes_in_all: made.bytes + 1,
            ..limits
        })
        .unwrap();
    let imported = saved.import(&exported, None).unwrap().recording;
    assert_eq!(saved.list().unwrap().recordings, [imported]);
}

#[test]
fn what_a_file_says_of_its_recording_is_read_without_control_characters() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let (recordings, made) =
        a_runtime_with_a_recording_of(&state_directory.path().join("first"), the_show("show"));
    let saved = recordings.saved().unwrap();
    change_the_facts_beside(&made, "runtime_version", json!("1.2\u{1b}]52;c;x\u{7}"));
    change_the_facts_beside(&made, "name", json!("Sh\u{7}ow"));
    let exported = state_directory.path().join("a\nb.pftrace");
    saved.export(&made.recording_id, &exported).unwrap();
    let imported = saved.import(&exported, None).unwrap().recording;
    assert_eq!(imported.runtime_version, "1.2]52;c;x");
    assert_eq!(
        imported.name, "Show",
        "the file's own name is none a recording takes"
    );
}
