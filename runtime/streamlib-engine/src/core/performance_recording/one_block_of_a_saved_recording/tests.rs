// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::performance_recording::blocks_and_values_of_a_node::{
    BlockOrValue, HowABlockEnded,
};
use crate::core::performance_recording::finished_engine_work::EngineWork;
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_block_or_value, a_recording_of, a_run, a_run_with_messages, beat, counted_passes,
    engine_work, lasting, messages_lost, passes_of, sent_outside_a_run,
};
use crate::core::performance_recording::requests_to_the_engine::{
    HandledRequest, RequestToTheEngine,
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

/// Each end of a message, as the name of the row, when it began and how many messages.
fn ends(
    recording: &RecordingInMemory,
    ends: &[BlockAtTheOtherEndOfMessages],
) -> Vec<(String, u64, u32)> {
    ends.iter()
        .map(|end| {
            let row = recording.rows[end.row as usize].name.clone();
            (row, end.began_after_ns, end.message_count)
        })
        .collect()
}

/// Fail-without-fix: the arrows a run's messages make are read of no recording, so nothing leads
/// from a run to the one whose picture it read.
#[test]
fn a_run_leads_to_those_whose_messages_it_read_and_to_those_that_read_its_own() {
    let recording = a_recording_of(
        &[
            // Runs are written as they end, so the one that began last is before one around it.
            a_run_with_messages(1, (30, 40), &[7, 8], &[]),
            a_run_with_messages(1, (10, 60), &[1], &[]),
            sent_outside_a_run(5, 65),
            a_run_with_messages(0, (70, 90), &[20], &[1, 5, 7, 8, 99]),
            a_run_with_messages(1, (100, 110), &[], &[20]),
            a_run_with_messages(2, (105, 120), &[], &[20]),
        ],
        200,
    );
    let row = |name| row_named(&recording, name);
    let reader = block_in(&recording, the_run_beginning_at(70, row("stage/node 0"))).unwrap();
    assert_eq!(
        ends(&recording, &reader.read_messages_of),
        [
            ("stage/node 1".to_owned(), 10, 1),
            ("stage/node 1".to_owned(), 30, 2),
            ("messages".to_owned(), 65, 1),
        ],
        "message 99 was sent before the recording began"
    );
    assert_eq!(reader.read_messages_of[1].depth, 1);
    assert_eq!(reader.read_messages_of[1].lasted_ns, 10);
    assert_eq!(
        ends(&recording, &reader.sent_messages_to),
        [
            ("stage/node 1".to_owned(), 100, 1),
            ("stage/node 2".to_owned(), 105, 1),
        ]
    );
    let inner = BlockOfARecordingAskedFor {
        depth: 1,
        ..the_run_beginning_at(30, row("stage/node 1"))
    };
    let inner = block_in(&recording, inner).unwrap();
    assert_eq!(
        ends(&recording, &inner.sent_messages_to),
        [("stage/node 0".to_owned(), 70, 2)]
    );
    assert_eq!(inner.read_messages_of, []);
}

/// Fail-without-fix: the arrow from a request to its handling reads as a message its node sent
/// itself, so a picture's path goes round in the node.
#[test]
fn a_request_leads_to_its_handling_and_is_no_message_of_its_node_to_itself() {
    let waited = BlockOrValue::Block {
        elapsed_ns: 30,
        thread_processor_time_ns: None,
        ended: HowABlockEnded::Finished,
        lane: 0,
        request: Some(RequestToTheEngine {
            number: 5,
            bytes: 300,
        }),
    };
    let handled = EngineWork::RequestHandled(HandledRequest {
        op: "refill".to_owned(),
        number: Some(5),
        bytes: 300,
        waited_for_its_turn: None,
        answered_after: None,
    });
    let recording = a_recording_of(
        &[
            a_run(0, beat(3), 10, 60),
            a_block_or_value("request refill", beat(3), 20, waited),
            engine_work(handled, 25, 10),
        ],
        200,
    );
    let request = the_run_beginning_at(20, row_named(&recording, "blocks"));
    let request = block_in(&recording, request).unwrap();
    assert_eq!(
        ends(&recording, &request.sent_messages_to),
        [("requests handled".to_owned(), 25, 1)]
    );
    assert!(recording.which_node_sent_to_which().is_empty());
}

/// Fail-without-fix: a point is made for each link a message is sent on, so all but the first link's
/// reader is lost.
#[test]
fn a_message_sent_outside_a_run_on_several_links_leads_to_each_reader() {
    let recording = a_recording_of(
        &[
            sent_outside_a_run(1, 10),
            sent_outside_a_run(2, 10),
            sent_outside_a_run(3, 11),
            a_run_with_messages(1, (20, 30), &[], &[1]),
            a_run_with_messages(2, (21, 31), &[], &[2]),
            a_run_with_messages(3, (22, 32), &[], &[3]),
        ],
        200,
    );
    let sent = the_run_beginning_at(10, row_named(&recording, "messages"));
    let sent = block_in(&recording, sent).unwrap();
    assert_eq!(
        ends(&recording, &sent.sent_messages_to),
        [
            ("stage/node 1".to_owned(), 20, 1),
            ("stage/node 2".to_owned(), 21, 1),
        ]
    );
}

/// Fail-without-fix: one message stated many times by both its ends makes as many arrows as both
/// multiplied, more than memory holds.
#[test]
fn a_message_stated_again_and_again_is_one_arrow() {
    let recording = a_recording_of(
        &[
            a_run_with_messages(1, (10, 20), &[7; 200], &[]),
            a_run_with_messages(0, (30, 40), &[], &[7; 200]),
        ],
        200,
    );
    let reader = the_run_beginning_at(30, row_named(&recording, "stage/node 0"));
    let reader = block_in(&recording, reader).unwrap();
    assert_eq!(
        ends(&recording, &reader.read_messages_of),
        [("stage/node 1".to_owned(), 10, 1)]
    );
}

#[test]
fn a_pass_is_answered_with_what_the_card_did_in_it_alone() {
    let recording = a_recording_of(
        &[
            counted_passes(beat(1), 100, 7, 64),
            counted_passes(beat(2), 200, 9, 128),
            passes_of(0, beat(3), &[(300, 10)]),
        ],
        1_000,
    );
    let row = row_named(&recording, "graphics card");
    let work_at = |at_ns| {
        block_in(&recording, the_run_beginning_at(at_ns, row))
            .unwrap()
            .graphics_work
    };
    assert_eq!(
        work_at(200),
        Some(WorkOfAGraphicsPass {
            draws: Some(1),
            picture_width: Some(1_920),
            triangles: Some(9),
            ..WorkOfAGraphicsPass::default()
        })
    );
    assert_eq!(
        work_at(110),
        Some(WorkOfAGraphicsPass {
            compute_shader_runs: Some(64),
            ..WorkOfAGraphicsPass::default()
        })
    );
    assert_eq!(work_at(300), None, "nothing was counted in it");
}
