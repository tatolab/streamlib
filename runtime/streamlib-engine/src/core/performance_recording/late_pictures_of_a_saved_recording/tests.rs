// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::performance_recording::finished_engine_work::EngineWork;
use crate::core::performance_recording::finished_events_awaiting_their_file::FinishedEventOfARecording;
use crate::core::performance_recording::finished_graphics_passes::QueueARecordedPassRanOn;
use crate::core::performance_recording::finished_node_run::{
    TickOfARecordedRun, WhatARecordedTickCounts,
};
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_recording_of, a_run, beat, engine_work, passes_of,
};
use streamlib_runtime_client_contract::local_api_wire_contract::WhatARecordedTickCountsOnTheWire;

/// A node that finishes a picture every 100 ns on ticks 0 to 7, but for that of tick 4, which a
/// shader compile holds up to 180 ns after the one before, and the next, 20 ns after it.
fn a_show_with_one_late_picture() -> Vec<FinishedEventOfARecording> {
    let mut events = vec![engine_work(
        EngineWork::ShaderCompile("glow".into()),
        395,
        90,
    )];
    for tick in 0..8_u64 {
        let on = beat(tick as i64);
        let began = tick * 100;
        let (run_ended, pass_began) = if tick == 4 {
            (began + 90, began + 110)
        } else {
            (began + 10, began + 30)
        };
        events.extend([
            a_run(0, on, began, run_ended),
            passes_of(0, on, &[(pass_began, 10)]),
        ]);
    }
    events
}

#[test]
fn a_picture_long_after_the_one_before_is_late_and_says_what_ran() {
    let recording = a_recording_of(&a_show_with_one_late_picture(), 1_000);
    let answered = late_pictures_in(&recording, None, None, 20).unwrap();
    assert_eq!(
        (
            answered.picture_count,
            answered.median_gap_ns,
            answered.late_after_ns,
            answered.late_picture_count
        ),
        (8, 100, 150, 1)
    );
    let [late] = answered.late_pictures.as_slice() else {
        panic!("one picture is late: {answered:?}");
    };
    assert_eq!((late.finished_after_ns, late.gap_ns), (520, 180));
    assert_eq!(late.tick, Some(4));
    assert_eq!(late.its_tick_began_after_ns, Some(400));
    // From 340 to 520: the run of tick 4, and that of tick 5 up to 510.
    assert_eq!(late.nodes_ran_for_ns, 100);
    assert_eq!(late.graphics_card_ran_passes_for_ns, 10);
    assert_eq!(late.waited_on_the_graphics_card_for_ns, 0);
    assert_eq!(late.shaders_compiled_for_ns, 90);
    let ran: Vec<_> = late
        .ran_the_longest
        .iter()
        .map(|ran| (ran.kind, ran.block_count, ran.lasted_ns_in_all))
        .collect();
    assert_eq!(
        ran,
        [
            (KindOfARecordedRow::Node, 2, 100),
            (KindOfARecordedRow::ShaderCompiles, 1, 90),
            (KindOfARecordedRow::GraphicsPasses, 1, 10),
        ]
    );
}

#[test]
fn what_is_late_can_be_asked_for_and_the_longest_gap_is_first() {
    let recording = a_recording_of(&a_show_with_one_late_picture(), 1_000);
    let answered = late_pictures_in(&recording, None, Some(99), 2).unwrap();
    assert_eq!(
        (answered.late_after_ns, answered.late_picture_count),
        (99, 6)
    );
    let gaps: Vec<_> = answered
        .late_pictures
        .iter()
        .map(|late| (late.finished_after_ns, late.gap_ns))
        .collect();
    assert_eq!(gaps, [(520, 180), (140, 100)]);
}

#[test]
fn time_two_nodes_ran_at_once_counts_once() {
    let events = [
        a_run(0, beat(0), 0, 1),
        passes_of(0, beat(0), &[(1, 9)]),
        a_run(1, beat(1), 20, 60),
        a_run(0, beat(1), 40, 80),
        passes_of(0, beat(1), &[(80, 20)]),
    ];
    let recording = a_recording_of(&events, 200);
    let answered = late_pictures_in(&recording, None, Some(50), 20).unwrap();
    assert_eq!(answered.late_pictures[0].nodes_ran_for_ns, 60);
}

#[test]
fn a_recording_of_no_node_has_no_late_picture_and_a_row_of_no_node_is_refused() {
    let nothing = a_recording_of(&[], 10);
    let answered = late_pictures_in(&nothing, None, None, 20).unwrap();
    assert_eq!((answered.row, answered.late_picture_count), (None, 0));
    assert!(late_pictures_in(&nothing, Some(0), None, 20).is_err());
}

/// `event`, its passes on the compute queue.
fn on_the_compute_queue(event: FinishedEventOfARecording) -> FinishedEventOfARecording {
    let FinishedEventOfARecording::GraphicsPasses(mut passes) = event else {
        unreachable!("passes are made");
    };
    passes.queue = QueueARecordedPassRanOn::Compute;
    FinishedEventOfARecording::GraphicsPasses(passes)
}

/// A run of the first node from `from_ns` to `to_ns` its thread spent `processor_time_ns` in.
fn a_run_that_took(
    processor_time_ns: u64,
    (from_ns, to_ns): (u64, u64),
) -> FinishedEventOfARecording {
    let FinishedEventOfARecording::NodeRun(mut run) = a_run(0, beat(1), from_ns, to_ns) else {
        unreachable!("a run is made");
    };
    run.measured.thread_processor_time_ns = Some(processor_time_ns);
    FinishedEventOfARecording::NodeRun(run)
}

#[test]
fn waits_every_queue_and_the_processor_time_of_the_gap_are_told() {
    let events = [
        a_run_that_took(3, (0, 5)),
        passes_of(0, beat(0), &[(10, 10)]),
        // Half of it before the gap, which is from 20 to 200.
        engine_work(EngineWork::WaitOnTheGraphicsCard, 10, 20),
        a_run_that_took(7, (15, 90)),
        a_run_that_took(4, (100, 150)),
        passes_of(0, beat(1), &[(100, 30), (180, 20)]),
        on_the_compute_queue(passes_of(0, beat(1), &[(120, 20)])),
        a_run_that_took(50, (190, 210)),
    ];
    let recording = a_recording_of(&events, 300);
    let answered = late_pictures_in(&recording, None, Some(100), 20).unwrap();
    let late = &answered.late_pictures[0];
    assert_eq!((late.finished_after_ns, late.gap_ns), (200, 180));
    assert_eq!(late.waited_on_the_graphics_card_for_ns, 10);
    assert_eq!(late.graphics_card_ran_passes_for_ns, 40 + 20);
    assert_eq!(late.nodes_ran_for_ns, 70 + 50 + 10);
    assert_eq!(late.processor_time_of_the_runs_that_ended_ns, Some(7 + 4));
}

#[test]
fn a_node_asked_for_by_its_row_is_late_on_its_own_interval() {
    let on_its_interval = |index, beat_epoch| {
        Some(TickOfARecordedRun {
            index,
            counts: WhatARecordedTickCounts::AnIntervalOfItsOwn,
            beat_epoch,
        })
    };
    let events = [
        a_run(0, beat(0), 0, 5),
        passes_of(0, beat(0), &[(5, 5)]),
        a_run(1, on_its_interval(0, 2), 0, 20),
        a_run(1, on_its_interval(1, 2), 30, 40),
        a_run(1, on_its_interval(1, 3), 90, 140),
    ];
    let recording = a_recording_of(&events, 300);
    let row = recording
        .rows
        .iter()
        .position(|row| row.name == "stage/node 1")
        .unwrap() as u32;
    let answered = late_pictures_in(&recording, Some(row), Some(50), 20).unwrap();
    assert_eq!(
        (
            answered.row,
            answered.node.as_deref(),
            answered.picture_count
        ),
        (Some(row), Some("stage/node 1"), 3)
    );
    let late = &answered.late_pictures[0];
    assert_eq!((late.tick, late.beat_epoch), (Some(1), Some(3)));
    assert_eq!(
        late.tick_counts,
        Some(WhatARecordedTickCountsOnTheWire::Interval)
    );
    assert_eq!(late.its_tick_began_after_ns, None);
    assert_eq!(late.processor_time_of_the_runs_that_ended_ns, None);
}

#[test]
fn no_more_than_the_few_that_ran_the_longest_are_named() {
    let mut events = vec![
        a_run(0, beat(0), 0, 1),
        passes_of(0, beat(0), &[(1, 9)]),
        a_run(0, beat(1), 900, 901),
        passes_of(0, beat(1), &[(901, 9)]),
    ];
    events.extend((0..20_u64).map(|nth| {
        engine_work(
            EngineWork::ShaderCompile(format!("shader {nth}")),
            20 + nth * 30,
            10 + nth,
        )
    }));
    let recording = a_recording_of(&events, 1_000);
    let answered = late_pictures_in(&recording, None, Some(50), 20).unwrap();
    let ran = &answered.late_pictures[0].ran_the_longest;
    assert_eq!(ran.len(), MOST_OF_WHAT_RAN);
    assert_eq!(
        (ran[0].name.as_str(), ran[0].lasted_ns_in_all),
        ("shader 19", 29)
    );
}
