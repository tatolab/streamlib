// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::Error;

/// Whether `recording_id` had to be read.
fn was_read(recordings: &RecordingsHeldInMemory, recording_id: &str) -> bool {
    let mut was_read = false;
    recordings
        .held_or_read(recording_id, || {
            was_read = true;
            Ok(RecordingInMemory::default())
        })
        .unwrap();
    was_read
}

#[test]
fn the_two_recordings_read_last_are_read_once() {
    let recordings = RecordingsHeldInMemory::default();
    assert!(was_read(&recordings, "first"));
    assert!(was_read(&recordings, "second"));
    assert!(!was_read(&recordings, "first"));
    assert!(was_read(&recordings, "third"));
    assert!(!was_read(&recordings, "first"));
    assert!(was_read(&recordings, "second"));
}

#[test]
fn a_recording_nobody_reads_is_let_go_and_read_again() {
    let recordings = RecordingsHeldInMemory {
        held_unread_for: Duration::from_millis(1),
        ..RecordingsHeldInMemory::default()
    };
    for _ in 0..2 {
        assert!(was_read(&recordings, "recording"));
        let until = Instant::now() + Duration::from_secs(20);
        while !recordings.held.lock().is_empty() {
            assert!(Instant::now() < until, "it is still held");
            std::thread::yield_now();
        }
    }
}

#[test]
fn a_recording_that_does_not_read_is_not_held() {
    let recordings = RecordingsHeldInMemory::default();
    let refused = recordings.held_or_read("damaged", || Err(Error::Runtime("damaged".to_owned())));
    assert!(refused.is_err());
    assert!(recordings.held.lock().is_empty());
    assert!(was_read(&recordings, "damaged"));
}

/// Moving about one recording goes on while the one it is compared with is read.
#[test]
fn a_recording_held_is_answered_while_another_is_read() {
    let recordings = RecordingsHeldInMemory::default();
    assert!(was_read(&recordings, "held"));
    recordings
        .held_or_read("other", || {
            assert!(!was_read(&recordings, "held"));
            Ok(RecordingInMemory::default())
        })
        .unwrap();
}
