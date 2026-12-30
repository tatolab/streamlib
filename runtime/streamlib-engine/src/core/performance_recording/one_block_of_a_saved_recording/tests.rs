// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::performance_recording::blocks_and_values_of_a_node::HowABlockEnded;
use crate::core::performance_recording::finished_engine_work::EngineWork;
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_block_or_value, a_recording_of, a_run, beat, engine_work, lasting, messages_lost, passes_of,
};

fn row_named(recording: &RecordingInMemory, name: &str) -> u32 {
    recording
        .rows
        .iter()
        .position(|row| row.name == name)
        .expect("the recording has the row") as u32
}

fn the_run_beginning_at(at_ns: u64, row: u32) -> BlockOfARecordingAskedFor {
    BlockOfARecordingAskedFor {
        row,
        depth: 0,
        began_after_ns: at_ns..=at_ns,
    }
}

/// Five ticks of two nodes, the first held up on the third; the second's passes run in between.
fn a_show_held_up_once() -> RecordingInMemory {
    let mut events = Vec::new();
    for tick in 0..5_u64 {
        let on = beat(100 + tick as i64);
        let at_ns = tick * 1_000;
        let takes_ns = if tick == 2 { 900 } else { 40 };
        events.extend([
            a_run(1, on, at_ns, at_ns + 10),
            a_run(0, on, at_ns + 5, at_ns + 5 + takes_ns),
            passes_of(1, on, &[(at_ns + 100, 50), (at_ns + 200, 70)]),
        ]);
    }
    a_recording_of(&events, 5_000)
}

#[test]
fn a_slow_run_is_answered_beside_its_usual_time_and_every_other_of_its_name() {
    let recording = a_show_held_up_once();
    let row = row_named(&recording, "stage/node 0");
    let slow = block_in(&recording, the_run_beginning_at(2_005, row)).unwrap();
    assert_eq!(slow.name, "stage/node 0");
    assert_eq!((slow.lasted_ns, slow.median_lasted_ns), (900, 40));
    assert_eq!(slow.tick, Some(102));
    assert_eq!(
        slow.tick_counts,
        Some(WhatARecordedTickCountsOnTheWire::Beat)
    );
    assert_eq!(slow.began_after_its_tick_ns, Some(5));
    assert_eq!(slow.of_its_name_count, 5);
    let (numbers, whole_numbers) = slow.of_its_name.split_at(5 * 3 * 8);
    let (numbers, _) = numbers.as_chunks();
    let numbers: Vec<_> = numbers
        .iter()
        .map(|bytes| f64::from_le_bytes(*bytes))
        .collect();
    assert_eq!(numbers[5..10], [40.0, 40.0, 900.0, 40.0, 40.0]);
    assert_eq!(numbers[10..], [100.0, 101.0, 102.0, 103.0, 104.0]);
    assert_eq!(slow.beat_epoch, 2);
    let (epochs, depths) = whole_numbers.split_at(5 * 4);
    assert_eq!(epochs, [2, 0, 0, 0].repeat(5));
    assert_eq!(depths, [0; 5 * 2]);
    assert_eq!(
        slow.processor_time_ns, None,
        "none was measured of a run here"
    );
}

#[test]
fn what_ran_at_the_same_time_is_by_row_the_longest_first() {
    let recording = a_show_held_up_once();
    let row = row_named(&recording, "stage/node 0");
    let slow = block_in(&recording, the_run_beginning_at(2_005, row)).unwrap();
    let ran: Vec<_> = slow
        .running_at_the_same_time
        .iter()
        .map(|ran| {
            let on_row = &recording.rows[ran.row as usize];
            (
                on_row.kind,
                ran.overlap_ns,
                ran.block_count,
                ran.began_after_ns,
            )
        })
        .collect();
    assert_eq!(
        ran,
        [
            (KindOfARecordedRow::GraphicsPasses, 120, 2, 2_200),
            (KindOfARecordedRow::Node, 5, 1, 2_000),
        ]
    );
}

#[test]
fn a_wait_and_what_is_of_its_own_node_do_not_run_at_the_same_time() {
    let on = beat(3);
    let recording = a_recording_of(
        &[
            a_run(0, on, 0, 100),
            a_block_or_value("sort", on, 10, lasting(80, HowABlockEnded::Finished)),
            engine_work(EngineWork::WaitOnTheGraphicsCard, 20, 5),
            engine_work(EngineWork::ShaderCompile("bloom.slang".to_owned()), 20, 5),
            a_block_or_value("sort", on, 30, lasting(10, HowABlockEnded::Finished)),
            messages_lost(4, 40),
        ],
        1_000,
    );
    let row_of = |kind| {
        recording
            .rows
            .iter()
            .position(|row| row.kind == kind)
            .unwrap() as u32
    };
    let its_depths = |block: &BlockOfARecording| block.of_its_name[2 * (3 * 8 + 4)..].to_vec();
    let sort = block_in(
        &recording,
        the_run_beginning_at(10, row_of(KindOfARecordedRow::Blocks)),
    )
    .unwrap();
    assert_eq!(sort.processor_time_ns, Some(1));
    assert_eq!(
        its_depths(&sort),
        [0, 0, 1, 0],
        "one sort is inside of the other"
    );
    let ran: Vec<_> = sort
        .running_at_the_same_time
        .iter()
        .map(|ran| (ran.row, &*ran.name))
        .collect();
    assert_eq!(
        ran,
        [(row_of(KindOfARecordedRow::ShaderCompiles), "bloom.slang")]
    );
    let lost = block_in(
        &recording,
        the_run_beginning_at(40, row_of(KindOfARecordedRow::Messages)),
    )
    .unwrap();
    assert_eq!(lost.running_at_the_same_time, []);
}

#[test]
fn the_longest_that_began_in_a_time_is_answered_and_none_is_refused() {
    let recording = a_show_held_up_once();
    let row = row_named(&recording, "stage/node 0");
    let asked_for = |from_ns, to_ns, depth, row| BlockOfARecordingAskedFor {
        row,
        depth,
        began_after_ns: from_ns..=to_ns,
    };
    let longest = block_in(&recording, asked_for(0, 5_000, 0, row)).unwrap();
    assert_eq!(longest.began_after_ns, 2_005);
    for refused in [
        asked_for(6, 1_000, 0, row),
        asked_for(5_000, 0, 0, row),
        asked_for(0, 5_000, 3, row),
        asked_for(0, 5_000, 0, 99),
    ] {
        block_in(&recording, refused).unwrap_err();
    }
}

#[test]
fn a_block_in_memory_takes_no_more_than_its_file_does() {
    assert_eq!(size_of::<BlockInMemory>(), 48);
}
