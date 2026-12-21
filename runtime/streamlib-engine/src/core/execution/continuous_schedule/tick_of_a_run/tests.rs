// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const SIXTIETH_NS: i64 = 16_666_667;

#[test]
fn the_first_run_takes_one_period_and_each_later_one_the_time_since_the_last() {
    let mut ticks = TicksOfANodesRuns::with_a_period_of(SIXTIETH_NS);

    let first = ticks.of_a_run_due(10, 166_666_667, 0);
    let second = ticks.of_a_run_due(11, 183_333_334, 0);

    assert_eq!(first.dt_ns, SIXTIETH_NS);
    assert_eq!(second.dt_ns, 16_666_667);
    assert_eq!(second.index, 11);
    assert_eq!(second.pace_ns, 183_333_334);
}

/// Mental-revert: a dt of one period whatever was skipped moves an object
/// half as far as it should after a dropped frame.
#[test]
fn a_run_after_a_skipped_tick_spans_both_ticks() {
    let mut ticks = TicksOfANodesRuns::with_a_period_of(SIXTIETH_NS);

    ticks.of_a_run_due(10, 166_666_667, 0);
    let after_a_skip = ticks.of_a_run_due(12, 200_000_000, 1);

    assert_eq!(after_a_skip.dt_ns, 33_333_333);
    assert_eq!(after_a_skip.ticks_skipped, 1);
}

/// An object at a constant speed moves the same distance every tick when it
/// moves by the ticks' dt, summed over an hour of 60/1 ticks with no drift.
#[test]
fn the_dts_of_an_hour_of_ticks_add_up_to_the_hour_exactly() {
    let beat = crate::core::context::ProjectBeat::DEFAULT;
    let mut ticks = TicksOfANodesRuns::with_a_period_of(beat.period_ns_rounded());
    let first = ticks.of_a_run_due(0, beat.pace_ns_of_tick(0), 0);

    let elapsed_ns: i64 = (1..=60 * 60 * 60)
        .map(|index| {
            ticks
                .of_a_run_due(index, beat.pace_ns_of_tick(index), 0)
                .dt_ns
        })
        .sum();

    assert_eq!(first.pace_ns, 0);
    assert_eq!(elapsed_ns, 3_600_000_000_000);
}

#[test]
fn the_tick_is_read_only_while_its_run_lasts() {
    let tick = TickOfARun {
        index: 3,
        pace_ns: 50_000_000,
        dt_ns: SIXTIETH_NS,
        ticks_skipped: 0,
        counts: WhatTheTickCounts::TheProjectsBeat,
    };

    assert_eq!(tick_of_the_run_in_progress(), None);
    let read_inside = run_on_a_tick(tick, tick_of_the_run_in_progress);

    assert_eq!(read_inside, Some(tick));
    assert_eq!(tick_of_the_run_in_progress(), None);
}

#[test]
fn a_run_that_panics_leaves_no_tick_behind() {
    let tick = TickOfARun {
        index: 1,
        pace_ns: 0,
        dt_ns: SIXTIETH_NS,
        ticks_skipped: 0,
        counts: WhatTheTickCounts::TheProjectsBeat,
    };

    let unwound = std::panic::catch_unwind(|| run_on_a_tick(tick, || panic!("the run failed")));

    assert!(unwound.is_err());
    assert_eq!(tick_of_the_run_in_progress(), None);
}

#[test]
fn only_a_run_on_the_beat_names_the_beat_tick_its_writes_carry() {
    let on_the_beat = TicksOfANodesRuns::on_the_projects_beat_with_a_period_of(SIXTIETH_NS)
        .of_a_run_due(7, 7 * SIXTIETH_NS, 0);
    let on_an_interval =
        TicksOfANodesRuns::with_a_period_of(SIXTIETH_NS).of_a_run_due(7, 7 * SIXTIETH_NS, 0);

    assert_eq!(beat_tick_of_the_run_in_progress(), None);
    assert_eq!(
        run_on_a_tick(on_the_beat, beat_tick_of_the_run_in_progress),
        Some(7)
    );
    assert_eq!(
        run_on_a_tick(on_an_interval, beat_tick_of_the_run_in_progress),
        None
    );
}

#[test]
fn only_a_run_a_reactive_node_follows_from_its_inputs_caps_its_newest_reads() {
    let followed = TicksOfANodesRuns::counting(
        WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs,
        SIXTIETH_NS,
    )
    .of_a_run_due(7, 7 * SIXTIETH_NS, 0);
    let on_the_beat = TicksOfANodesRuns::on_the_projects_beat_with_a_period_of(SIXTIETH_NS)
        .of_a_run_due(7, 7 * SIXTIETH_NS, 0);

    assert_eq!(
        run_on_a_tick(followed, || (
            beat_tick_of_the_run_in_progress(),
            beat_tick_a_run_reads_up_to()
        )),
        (Some(7), Some(7))
    );
    assert_eq!(
        run_on_a_tick(on_the_beat, beat_tick_a_run_reads_up_to),
        None,
        "a continuous node's newest reads take the newest message, whatever its tick"
    );
}

#[test]
fn a_run_on_the_ticks_of_device_frames_caps_its_newest_reads() {
    let on_a_device_frame = TicksOfANodesRuns::counting_the_beats_period_per_tick(
        WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames,
        SIXTIETH_NS,
    )
    .of_a_run_due(7, 7 * SIXTIETH_NS + 1_234, 0);

    assert_eq!(
        run_on_a_tick(on_a_device_frame, || (
            beat_tick_of_the_run_in_progress(),
            beat_tick_a_run_reads_up_to()
        )),
        (Some(7), Some(7))
    );
}

#[test]
fn a_run_on_the_ticks_of_device_frames_counts_dt_by_the_beats_period_whatever_its_captures() {
    let mut ticks = TicksOfANodesRuns::counting_the_beats_period_per_tick(
        WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames,
        SIXTIETH_NS,
    );
    let first = ticks.of_a_run_due(100, 1_000_000_000, 0);
    let jittered_early = ticks.of_a_run_due(101, 1_000_000_000 + SIXTIETH_NS - 2_000_000, 0);
    let after_a_skipped_tick =
        ticks.of_a_run_due(103, 1_000_000_000 + 3 * SIXTIETH_NS + 1_500_000, 1);

    assert_eq!(first.dt_ns, SIXTIETH_NS);
    assert_eq!(jittered_early.dt_ns, SIXTIETH_NS);
    assert_eq!(
        jittered_early.pace_ns,
        1_000_000_000 + SIXTIETH_NS - 2_000_000
    );
    assert_eq!(after_a_skipped_tick.dt_ns, 2 * SIXTIETH_NS);
    assert_eq!(after_a_skipped_tick.ticks_skipped, 1);
}
