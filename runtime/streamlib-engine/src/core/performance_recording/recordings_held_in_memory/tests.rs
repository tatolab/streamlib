// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::convert::Infallible;

use super::*;

/// Whether `recording_id` had to be read.
fn was_read(recordings: &RecordingsHeldInMemory, recording_id: &str) -> bool {
    let mut was_read = false;
    let Ok(_) = recordings.held_or_read(recording_id, || {
        was_read = true;
        Ok::<_, Infallible>(RecordingInMemory::default())
    });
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
    assert_eq!(
        recordings.held_or_read("damaged", || Err("damaged")).err(),
        Some("damaged")
    );
    assert!(was_read(&recordings, "damaged"));
}
