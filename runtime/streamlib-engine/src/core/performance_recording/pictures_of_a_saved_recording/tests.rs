// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::performance_recording::finished_events_awaiting_their_file::FinishedEventOfARecording;
use crate::core::performance_recording::finished_node_run::{
    TickOfARecordedRun, WhatARecordedTickCounts,
};
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_recording_of, a_run, a_run_with_messages, beat, passes_of, read_outside_a_run,
    sent_outside_a_run,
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

/// Tick `index` as `counts` counts it, after the project's beat changed `beat_epoch` times.
fn tick_of(
    counts: WhatARecordedTickCounts,
    beat_epoch: u64,
    index: i64,
) -> Option<TickOfARecordedRun> {
    Some(TickOfARecordedRun {
        index,
        counts,
        beat_epoch,
    })
}

#[test]
fn a_node_on_its_own_interval_is_not_taken_for_the_one_the_picture_leaves_by() {
    let mut events = Vec::new();
    for tick in 0..3_u64 {
        let on = beat(tick as i64);
        events.push(passes_of(0, on, &[(tick * 100 + 10, 5)]));
        events.push(a_run(0, on, tick * 100, tick * 100 + 5));
    }
    for tick in 0..30_u64 {
        let on = tick_of(WhatARecordedTickCounts::AnIntervalOfItsOwn, 2, tick as i64);
        events.push(passes_of(1, on, &[(tick * 10 + 5, 2)]));
        events.push(a_run(1, on, tick * 10, tick * 10 + 1));
    }
    let recording = a_recording_of(&events, 1_000);
    let answered = pictures_in(&recording, None).unwrap();
    assert_eq!(
        recording.rows[answered.row.unwrap() as usize].name,
        "stage/node 0"
    );
    assert_eq!((answered.picture_count, answered.tick_count), (3, 3));
}

#[test]
fn a_tick_with_no_pass_has_the_picture_its_run_ended_with() {
    let events = [
        a_run(0, beat(1), 0, 5),
        passes_of(0, beat(1), &[(6, 4)]),
        a_run(0, beat(2), 100, 105),
        a_run(0, None, 150, 151),
    ];
    let answered = pictures_in(&a_recording_of(&events, 200), None).unwrap();
    assert_eq!(
        float64s(&answered.pictures, answered.picture_count, 1),
        [[10.0, 105.0, 151.0]]
    );
}

#[test]
fn a_tick_counted_anew_after_the_beat_changed_is_another_tick() {
    let the_beat = WhatARecordedTickCounts::TheProjectsBeat;
    let events = [
        a_run(0, tick_of(the_beat, 1, 7), 0, 5),
        a_run(0, tick_of(the_beat, 2, 7), 100, 105),
    ];
    let answered = pictures_in(&a_recording_of(&events, 200), None).unwrap();
    assert_eq!((answered.picture_count, answered.tick_count), (2, 2));
    let after_the_numbers = &answered.pictures[2 * 16..];
    assert_eq!(after_the_numbers, [1, 0, 0, 0, 2, 0, 0, 0, 1, 1]);
}

/// The name of the node the pictures of `events` are taken from.
fn node_taken_from(events: &[FinishedEventOfARecording]) -> String {
    let recording = a_recording_of(events, 1_000);
    let row = pictures_in(&recording, None).unwrap().row.unwrap();
    recording.rows[row as usize].name.clone()
}

/// A node that draws on each of six ticks.
fn drawing_on_every_tick(row: u32) -> Vec<FinishedEventOfARecording> {
    (0..6)
        .flat_map(|tick| {
            let at_ns = tick * 100;
            [
                a_run(row, beat(tick as i64), at_ns, at_ns + 5),
                passes_of(row, beat(tick as i64), &[(at_ns + 10, 5)]),
            ]
        })
        .collect()
}

/// A node that draws on the first of six ticks alone, after every other.
fn drawing_on_one_tick(row: u32) -> Vec<FinishedEventOfARecording> {
    vec![
        a_run(row, beat(0), 20, 30),
        passes_of(row, beat(0), &[(40, 300)]),
    ]
}

/// Fail-without-fix: take the node last on the most ticks, and a scene too slow for its ticks is
/// judged by a small node that feeds it.
#[test]
fn a_node_that_feeds_another_that_draws_is_not_the_one_the_picture_leaves_by() {
    let mut events = [drawing_on_every_tick(0), drawing_on_one_tick(2)].concat();
    assert_eq!(node_taken_from(&events), "stage/node 0");
    // By way of a node that draws nothing.
    events.extend([
        a_run_with_messages(0, (700, 701), &[1], &[]),
        a_run_with_messages(1, (702, 703), &[2], &[1]),
        a_run_with_messages(2, (704, 705), &[], &[2]),
    ]);
    assert_eq!(node_taken_from(&events), "stage/node 2");
}

/// Fail-without-fix: follow the rows messages are on alone, and one another thread of a node sent or
/// read, which is on a row of its own, leads nowhere.
#[test]
fn messages_sent_and_read_outside_of_runs_lead_from_node_to_node_too() {
    let events = [
        drawing_on_every_tick(0),
        drawing_on_one_tick(2),
        vec![
            sent_outside_a_run(1, 700),
            read_outside_a_run(1, 1, 701),
            a_run_with_messages(1, (702, 703), &[2], &[]),
            read_outside_a_run(2, 2, 704),
        ],
    ]
    .concat();
    assert_eq!(node_taken_from(&events), "stage/node 2");
}

#[test]
fn a_node_that_draws_seldom_and_feeds_the_last_one_is_not_it() {
    let events = [
        drawing_on_one_tick(0),
        drawing_on_every_tick(1),
        vec![
            a_run_with_messages(0, (700, 701), &[1], &[]),
            a_run_with_messages(1, (702, 703), &[], &[1]),
        ],
    ]
    .concat();
    assert_eq!(node_taken_from(&events), "stage/node 1");
}

/// Two nodes that feed each other, as one that draws over its last picture does, feed a third.
#[test]
fn nodes_that_feed_each_other_are_told_apart_by_what_is_outside_of_their_loop() {
    let each_other = [
        a_run_with_messages(0, (700, 701), &[1], &[]),
        a_run_with_messages(1, (702, 703), &[2], &[1]),
        a_run_with_messages(0, (704, 705), &[], &[2]),
    ];
    let mut events = [
        drawing_on_every_tick(0),
        drawing_on_one_tick(1),
        each_other.to_vec(),
    ]
    .concat();
    assert_eq!(node_taken_from(&events), "stage/node 0");
    events.extend(drawing_on_one_tick(2));
    events.extend([
        a_run_with_messages(1, (706, 707), &[3], &[]),
        a_run_with_messages(2, (708, 709), &[], &[3]),
    ]);
    assert_eq!(node_taken_from(&events), "stage/node 2");
}

/// Fail-without-fix: take a run on no tick as finished when it ends on the processor, and the gap
/// to the next picture holds the time its passes took too.
#[test]
fn a_run_on_no_tick_has_the_picture_its_passes_ended_with() {
    let events = [
        a_run(0, beat(1), 0, 5),
        passes_of(0, beat(1), &[(6, 4)]),
        a_run(0, None, 100, 105),
        passes_of(0, None, &[(106, 4), (110, 30)]),
        a_run(0, beat(2), 120, 125),
        passes_of(0, beat(2), &[(141, 9)]),
        a_run(0, None, 200, 205),
        passes_of(0, None, &[(206, 14)]),
        a_run(0, None, 300, 301),
    ];
    let answered = pictures_in(&a_recording_of(&events, 400), None).unwrap();
    assert_eq!(
        float64s(&answered.pictures, answered.picture_count, 1),
        [[10.0, 140.0, 150.0, 220.0, 301.0]]
    );
}

/// A thread of the node that begins passes between its runs, on no tick, as it loads a texture.
#[test]
fn passes_begun_between_runs_are_of_no_run_before_the_last_one_on_a_tick() {
    let events = [
        a_run(0, None, 0, 5),
        passes_of(0, None, &[(6, 14)]),
        a_run(0, beat(1), 100, 105),
        passes_of(0, beat(1), &[(106, 4)]),
        passes_of(0, None, &[(150, 20)]),
    ];
    let answered = pictures_in(&a_recording_of(&events, 400), None).unwrap();
    assert_eq!(
        float64s(&answered.pictures, answered.picture_count, 1),
        [[20.0, 110.0]]
    );
}

/// The passes of a node that is no shader do not say a tick of its own interval.
#[test]
fn a_run_on_its_own_interval_has_the_picture_its_passes_ended_with() {
    let its_own = |index| tick_of(WhatARecordedTickCounts::AnIntervalOfItsOwn, 2, index);
    let events = [
        a_run(0, its_own(0), 0, 5),
        passes_of(0, None, &[(6, 14)]),
        a_run(0, its_own(1), 100, 105),
        passes_of(0, None, &[(106, 24)]),
    ];
    let answered = pictures_in(&a_recording_of(&events, 400), None).unwrap();
    assert_eq!(
        float64s(&answered.pictures, answered.picture_count, 2),
        [[20.0, 130.0], [0.0, 1.0]]
    );
}

/// Fail-without-fix: look at the passes inside of no other alone, and one that began before the one
/// before it ended is left out.
#[test]
fn a_pass_that_began_before_another_ended_can_finish_the_picture() {
    let events = [
        a_run(0, beat(1), 0, 5),
        passes_of(0, beat(1), &[(10, 20), (25, 15)]),
    ];
    let answered = pictures_in(&a_recording_of(&events, 200), None).unwrap();
    assert_eq!(
        float64s(&answered.pictures, answered.picture_count, 1),
        [[40.0]]
    );
}
