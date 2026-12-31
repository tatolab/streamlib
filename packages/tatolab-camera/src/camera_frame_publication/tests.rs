// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// Fail-without-fix: a camera that skips pictures looks like a project that stutters.
#[test]
fn each_gap_in_the_cameras_sequence_adds_what_it_passed_over() {
    let mut frames = FramesPassedOverInASequence::default();
    let told = [40, 41, 44, 45, 47].map(|place| frames.passed_over_in_all_if_more_before(place));
    assert_eq!(
        told,
        [None, None, Some(2), None, Some(3)],
        "the first says nothing of those before it"
    );
}

/// A driver's sequence is 32 bits and begins again at zero, as it does for a stream started anew.
#[test]
fn a_sequence_that_begins_again_lost_nothing() {
    let mut frames = FramesPassedOverInASequence::default();
    let told =
        [u64::from(u32::MAX), 0, 1, 3].map(|place| frames.passed_over_in_all_if_more_before(place));
    assert_eq!(told, [None, None, None, Some(1)]);
}
