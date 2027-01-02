// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::{Duration, Instant};

use streamlib_runtime_client_contract::local_api_wire_contract::{
    EventsOfASavedRecording, RecordingLimits, SavedRecordingOnTheWire, WhyARecordingEndedOnTheWire,
};

use super::{ChangeOfTheSavedRecordings, WhatARecordingIsOf};
use crate::core::Error;
use crate::core::performance_recording::PerformanceRecordingsOfThisRuntime;
use crate::core::performance_recording::WhetherTheCardTimesASubmission;
use crate::core::performance_recording::tests::{
    an_agent, recordings_saved_in, slices_of_the_file_at, the_show,
};

/// A recording of [`the_show`] made and stopped at once.
fn a_recording_made(recordings: &PerformanceRecordingsOfThisRuntime) -> String {
    a_recording_made_of(recordings, the_show("show"))
}

/// A recording of `what_it_is_of` made and stopped at once.
pub(in crate::core::performance_recording) fn a_recording_made_of(
    recordings: &PerformanceRecordingsOfThisRuntime,
    what_it_is_of: WhatARecordingIsOf,
) -> String {
    let started = recordings
        .start_a_recording_of_the_project(what_it_is_of, None, None, |_| None)
        .unwrap();
    recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    started.recording_id
}

fn the_recordings_listed(
    recordings: &PerformanceRecordingsOfThisRuntime,
) -> Vec<SavedRecordingOnTheWire> {
    recordings.saved().unwrap().list().unwrap().recordings
}

#[test]
fn a_recording_is_listed_from_its_start_to_after_the_runtime_that_made_it() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    assert_eq!(the_recordings_listed(&recordings), []);
    let mut changes = recordings.saved().unwrap().listen_for_each_change();
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    let [under_way] = &the_recordings_listed(&recordings)[..] else {
        panic!("one recording is listed");
    };
    assert_eq!(under_way.ended, None);
    assert!(under_way.so_far.is_some());
    assert!(under_way.began_at_unix_ms > 0);
    let saved = recordings.saved().unwrap();
    for refusal in [
        saved.delete(&started.recording_id).unwrap_err(),
        saved
            .export(
                &started.recording_id,
                &state_directory.path().join("copy.pftrace"),
            )
            .unwrap_err(),
    ] {
        assert!(refusal.to_string().contains("under way"), "{refusal}");
    }

    let stopped = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    for _began_then_ended in 0..2 {
        assert_eq!(
            changes.try_recv().unwrap(),
            ChangeOfTheSavedRecordings::Recording(started.recording_id.clone())
        );
    }

    let by_the_next_runtime = the_recordings_listed(&recordings_saved_in(state_directory.path()));
    assert_eq!(by_the_next_runtime, the_recordings_listed(&recordings));
    let [listed] = &by_the_next_runtime[..] else {
        panic!("one recording is listed");
    };
    assert_eq!(listed.name, "The Show");
    assert_eq!(listed.project_name, "Tour");
    assert_eq!(listed.so_far, None);
    assert_eq!(listed.path, stopped.path);
    assert_eq!(listed.bytes, stopped.path.metadata().unwrap().len());
    let ended = listed.ended.as_ref().unwrap();
    assert_eq!(ended.recorded_for_ms, stopped.recorded_for_ms);
    assert_eq!(
        ended.events,
        Some(EventsOfASavedRecording {
            recorded: 0,
            lost: 0
        })
    );
    assert_eq!(ended.because, WhyARecordingEndedOnTheWire::Stopped);
}

#[test]
fn a_recording_under_way_is_listed_with_what_it_holds_so_far() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    let recorder = recordings.recorder_of_the_project("show");
    recorder.row_of_the_node(&"render-1".into(), None, "render");
    let its_run = recorder
        .run_graphics_work_is_for("render-1", None)
        .expect("the project is recorded");
    drop(
        its_run
            .about_to_submit()
            .submitted(WhetherTheCardTimesASubmission::ItDoes),
    );
    recordings
        .add_a_marker_to(&started.recording_id, "Turned the bloom up", &an_agent())
        .unwrap();

    let marker_was_written_by = Instant::now() + Duration::from_secs(10);
    let so_far = loop {
        let so_far = the_recordings_listed(&recordings)[0].so_far.unwrap();
        if so_far.events.recorded > 0 {
            break so_far;
        }
        assert!(
            Instant::now() < marker_was_written_by,
            "the marker is not listed"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(
        so_far.events,
        EventsOfASavedRecording {
            recorded: 1,
            lost: 1
        }
    );
    let stopped = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    assert!(so_far.recorded_for_ms > 0);
    assert!(so_far.recorded_for_ms <= stopped.recorded_for_ms);
}

#[test]
fn a_recording_its_runtime_left_unended_is_listed_interrupted() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();

    let [listed] = &the_recordings_listed(&recordings_saved_in(state_directory.path()))[..] else {
        panic!("one recording is listed");
    };
    let ended = listed.ended.as_ref().unwrap();
    assert_eq!(ended.because, WhyARecordingEndedOnTheWire::Interrupted);
    assert_eq!(ended.events, None);
    recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
}

#[test]
fn a_recording_is_renamed_kept_exported_and_deleted() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(&state_directory.path().join("recordings"));
    let recording_id = a_recording_made(&recordings);
    let saved = recordings.saved().unwrap();

    let renamed = saved
        .change(&recording_id, Some(" Before the fix "), None)
        .unwrap()
        .recording;
    assert_eq!(
        (renamed.name.as_str(), renamed.is_kept),
        ("Before the fix", false)
    );
    let kept = saved.change(&recording_id, None, Some(true)).unwrap();
    assert_eq!(
        (kept.recording.name.as_str(), kept.recording.is_kept),
        ("Before the fix", true)
    );
    for (name, is_kept) in [(None, None), (Some("  "), None), (Some("a\nb"), Some(true))] {
        assert!(matches!(
            saved.change(&recording_id, name, is_kept),
            Err(Error::Configuration(_))
        ));
    }

    let copy = state_directory.path().join("copy.pftrace");
    let exported = saved.export(&recording_id, &copy).unwrap();
    let in_the_copy = std::fs::read(&copy).unwrap();
    assert!(in_the_copy.ends_with(&std::fs::read(&kept.recording.path).unwrap()));
    assert_eq!(exported.bytes, in_the_copy.len() as u64);
    assert!(exported.notice.contains("private"), "{}", exported.notice);
    assert!(
        saved.export(&recording_id, &copy).is_err(),
        "a file that is there is not written over"
    );
    assert!(copy.is_file());
    assert!(matches!(
        saved.export(&recording_id, std::path::Path::new("copy.pftrace")),
        Err(Error::Configuration(_))
    ));

    saved.delete(&recording_id).unwrap();
    assert_eq!(the_recordings_listed(&recordings), []);
    assert_eq!(
        std::fs::read_dir(state_directory.path().join("recordings"))
            .unwrap()
            .count(),
        0
    );
    assert!(matches!(
        saved.delete(&recording_id),
        Err(Error::NotFound(_))
    ));
}

#[test]
fn a_recording_id_that_is_a_path_reaches_no_file() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let elsewhere = recordings_saved_in(&state_directory.path().join("elsewhere"));
    let recording_id = a_recording_made(&elsewhere);
    let recordings = recordings_saved_in(&state_directory.path().join("recordings"));
    a_recording_made(&recordings);
    for path in [
        format!("../elsewhere/{recording_id}"),
        state_directory
            .path()
            .join("elsewhere")
            .join(&recording_id)
            .display()
            .to_string(),
        "..".to_owned(),
        String::new(),
    ] {
        assert!(matches!(
            recordings.saved().unwrap().delete(&path),
            Err(Error::NotFound(_))
        ));
    }
    assert_eq!(the_recordings_listed(&elsewhere).len(), 1);
}

#[test]
fn a_new_recording_past_the_limit_deletes_the_oldest_and_never_a_kept_one() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let saved = recordings.saved().unwrap();
    let kept = a_recording_made(&recordings);
    saved.change(&kept, None, Some(true)).unwrap();
    let mut made = Vec::new();
    for _ in 0..3 {
        // Two that began in one millisecond are deleted in no stated order.
        std::thread::sleep(Duration::from_millis(5));
        made.push(a_recording_made(&recordings));
    }
    let bytes_of_one = the_recordings_listed(&recordings)[0].bytes;
    let ids = |recordings: &PerformanceRecordingsOfThisRuntime| {
        the_recordings_listed(recordings)
            .into_iter()
            .map(|recording| recording.recording_id)
            .collect::<Vec<_>>()
    };

    let room_for_three = bytes_of_one * 3 + bytes_of_one / 2;
    saved
        .change_the_limits(|limits| RecordingLimits {
            most_bytes_in_all: room_for_three,
            ..limits
        })
        .unwrap();
    assert_eq!(
        ids(&recordings).len(),
        4,
        "changing the limits deletes none"
    );
    std::thread::sleep(Duration::from_millis(5));
    let latest = a_recording_made(&recordings);
    assert_eq!(
        ids(&recordings),
        [latest.clone(), made[2].clone(), kept.clone()]
    );

    saved
        .change_the_limits(|limits| RecordingLimits {
            most_bytes_in_all: 1,
            ..limits
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let alone = a_recording_made(&recordings);
    assert_eq!(ids(&recordings), [alone, kept]);
}

#[test]
fn the_limits_outlive_the_runtime_and_hold_the_next_recording() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let limits = RecordingLimits {
        most_bytes_in_all: 5_000,
        longest_seconds: 7,
        least_free_bytes: 10,
    };
    recordings
        .saved()
        .unwrap()
        .change_the_limits(|_| limits)
        .unwrap();
    assert!(matches!(
        recordings
            .saved()
            .unwrap()
            .change_the_limits(|limits| RecordingLimits {
                longest_seconds: 0,
                ..limits
            }),
        Err(Error::Configuration(_))
    ));

    let next = recordings_saved_in(state_directory.path());
    assert_eq!(next.saved().unwrap().list().unwrap().limits, limits);
    let started = next
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    assert_eq!(started.ends_by_itself_after_seconds, 7);
    next.end_every_recording_as_the_runtime_shuts_down();
    assert!(matches!(
        next.start_a_recording_of_the_project(
            the_show("show"),
            None,
            Some(Duration::from_secs(8)),
            |_| None
        ),
        Err(Error::Configuration(_))
    ));
}

#[test]
fn a_recording_ends_saved_as_the_disk_is_nearly_full_and_none_starts_then() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    // More than any disk has free, so this one is nearly full from now on.
    recordings
        .saved()
        .unwrap()
        .change_the_limits(|limits| RecordingLimits {
            least_free_bytes: u64::MAX,
            ..limits
        })
        .unwrap();
    while recorder.a_recording_is_under_way() {
        std::thread::yield_now();
    }

    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    assert_eq!(
        saved.ended_because,
        WhyARecordingEndedOnTheWire::DiskNearlyFull
    );
    assert_eq!(
        slices_of_the_file_at(&saved.path)[0].fact("ended_because"),
        Some("disk_nearly_full")
    );
    let refusal = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("MB free"), "{refusal}");
    assert_eq!(the_recordings_listed(&recordings).len(), 1);
}

#[test]
fn a_recording_whose_facts_do_not_read_counts_towards_the_limit_and_can_be_deleted() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let saved = recordings.saved().unwrap();
    let damaged = a_recording_made(&recordings);
    let whole = a_recording_made(&recordings);
    let bytes_of_one = the_recordings_listed(&recordings)[0].bytes;
    std::fs::write(
        state_directory
            .path()
            .join(format!("{damaged}.recording.json")),
        "{",
    )
    .unwrap();
    assert_eq!(the_recordings_listed(&recordings).len(), 1);

    saved
        .change_the_limits(|limits| RecordingLimits {
            most_bytes_in_all: bytes_of_one * 2 + bytes_of_one / 2,
            ..limits
        })
        .unwrap();
    a_recording_made(&recordings);
    assert!(
        the_recordings_listed(&recordings)
            .iter()
            .all(|recording| recording.recording_id != whole)
    );
    saved.delete(&damaged).unwrap();
    assert!(
        std::fs::read_dir(state_directory.path())
            .unwrap()
            .all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(&damaged))
    );
}

#[test]
fn a_copy_of_a_kept_recordings_facts_never_has_it_deleted() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let saved = recordings.saved().unwrap();
    let kept = a_recording_made(&recordings);
    std::fs::copy(
        state_directory
            .path()
            .join(format!("{kept}.recording.json")),
        state_directory
            .path()
            .join(format!("{kept} copy.recording.json")),
    )
    .unwrap();
    saved.change(&kept, None, Some(true)).unwrap();
    saved
        .change_the_limits(|limits| RecordingLimits {
            most_bytes_in_all: 1,
            ..limits
        })
        .unwrap();
    a_recording_made(&recordings);
    assert!(
        the_recordings_listed(&recordings)
            .iter()
            .any(|recording| recording.recording_id == kept)
    );
}

#[test]
fn limits_that_do_not_read_delete_nothing_until_they_are_set_again() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    a_recording_made(&recordings_saved_in(state_directory.path()));
    // Past the default limit without taking the space: the file holds no block for its hole.
    let oldest = &the_recordings_listed(&recordings_saved_in(state_directory.path()))[0].path;
    std::fs::File::options()
        .write(true)
        .open(oldest)
        .unwrap()
        .set_len(RecordingLimits::default().most_bytes_in_all + 1)
        .unwrap();
    std::fs::write(state_directory.path().join("limits.json"), "{").unwrap();

    let recordings = recordings_saved_in(state_directory.path());
    a_recording_made(&recordings);
    assert_eq!(the_recordings_listed(&recordings).len(), 2);
    recordings
        .saved()
        .unwrap()
        .change_the_limits(|limits| limits)
        .unwrap();
    a_recording_made(&recordings);
    assert_eq!(the_recordings_listed(&recordings).len(), 2);
    assert!(!oldest.exists());
}
