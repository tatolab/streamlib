// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::performance_recording::finished_events_awaiting_their_file::FinishedEventOfARecording;
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_recording_of, a_run, beat, passes_of,
};

/// The first `numbers` float64 arrays of an answer of `count` each.
fn float64s(bytes: &[u8], count: u32, numbers: usize) -> Vec<Vec<f64>> {
    let (numbers_read, _) = bytes.as_chunks();
    numbers_read
        .iter()
        .map(|number| f64::from_le_bytes(*number))
        .collect::<Vec<_>>()
        .chunks(count.max(1) as usize)
        .take(numbers)
        .map(<[f64]>::to_vec)
        .collect()
}

/// Two nodes at each of three ticks: the first renders, its passes ending late in the second; the
/// other joins them, after it; a third, of its own code, runs longer than a tick.
fn a_show() -> Vec<FinishedEventOfARecording> {
    let mut events = Vec::new();
    for tick in 0..3_u64 {
        let on = beat(8_410 + tick as i64);
        let at_ns = tick * 100;
        events.extend([
            a_run(0, on, at_ns, at_ns + 5),
            passes_of(0, on, &[(at_ns + 10, 20), (at_ns + 40, 10)]),
            a_run(1, on, at_ns + 2, at_ns + 4),
            passes_of(1, on, &[(at_ns + 60, if tick == 1 { 25 } else { 5 })]),
        ]);
    }
    events.push(a_run(2, beat(8_410), 1, 150));
    events
}

#[test]
fn a_picture_is_finished_as_the_last_pass_of_its_tick_is() {
    let recording = a_recording_of(&a_show(), 1_000);
    let answered = pictures_in(&recording, None).unwrap();
    let row = answered.row.expect("a node finishes last");
    assert_eq!(recording.rows[row as usize].name, "stage/node 1");
    assert_eq!(
        float64s(&answered.pictures, answered.picture_count, 2),
        [[65.0, 185.0, 265.0], [8_410.0, 8_411.0, 8_412.0]]
    );
    assert_eq!(
        float64s(&answered.ticks, answered.tick_count, 2),
        [[0.0, 100.0, 200.0], [8_410.0, 8_411.0, 8_412.0]]
    );
    assert_eq!(answered.ticks.len(), 3 * 20);
}

#[test]
fn the_pictures_of_another_node_are_answered_by_its_row() {
    let recording = a_recording_of(&a_show(), 1_000);
    let row_named = |name: &str| {
        recording
            .rows
            .iter()
            .position(|row| row.name == name)
            .unwrap() as u32
    };
    let of_its_own_code = pictures_in(&recording, Some(row_named("stage/node 2"))).unwrap();
    assert_eq!(
        float64s(&of_its_own_code.pictures, of_its_own_code.picture_count, 2),
        [[150.0], [8_410.0]]
    );
    let refusal = pictures_in(&recording, Some(0)).unwrap_err().to_string();
    assert!(refusal.contains("row 0"), "{refusal}");
    assert!(pictures_in(&recording, Some(99)).is_err());
}

#[test]
fn a_recording_with_no_passes_has_the_pictures_of_the_node_whose_runs_end_last() {
    let events = [
        a_run(0, beat(1), 0, 5),
        a_run(1, beat(1), 6, 9),
        a_run(0, beat(2), 100, 105),
        a_run(1, beat(2), 106, 109),
    ];
    let recording = a_recording_of(&events, 200);
    let answered = pictures_in(&recording, None).unwrap();
    assert_eq!(
        float64s(&answered.pictures, answered.picture_count, 2),
        [[9.0, 109.0], [1.0, 2.0]]
    );
}

#[test]
fn a_recording_of_no_node_has_no_picture() {
    let answered = pictures_in(&a_recording_of(&[], 10), None).unwrap();
    assert_eq!((answered.row, answered.picture_count), (None, 0));
    assert_eq!(answered.tick_count, 0);
}
