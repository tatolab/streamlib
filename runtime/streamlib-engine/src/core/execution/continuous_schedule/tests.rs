// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::context::ProjectBeat;

#[test]
fn a_continuous_deadline_steps_one_interval_on_its_grid() {
    assert_eq!(next_continuous_deadline_ns(1_000, 100, 1_050), 1_100);
    assert_eq!(next_continuous_deadline_ns(1_000, 100, 900), 1_100);
}

#[test]
fn a_run_that_ends_on_its_next_deadline_keeps_the_grid() {
    assert_eq!(next_continuous_deadline_ns(1_000, 100, 1_100), 1_100);
}

#[test]
fn an_overrun_runs_again_at_once_instead_of_waiting_for_the_next_grid_slot() {
    assert_eq!(next_continuous_deadline_ns(1_000, 100, 1_117), 1_117);
    assert_eq!(next_continuous_deadline_ns(1_000, 100, 1_350), 1_350);
}

/// How many runs of `run_ns` each a continuous loop on `interval_ns` starts in one second.
fn runs_in_one_second(interval_ns: i64, run_ns: i64) -> u32 {
    let (mut deadline_ns, mut runs) = (0_i64, 0);
    while deadline_ns < 1_000_000_000 {
        runs += 1;
        deadline_ns = next_continuous_deadline_ns(deadline_ns, interval_ns, deadline_ns + run_ns);
    }
    runs
}

#[test]
fn a_frame_a_little_over_its_16_ms_interval_runs_near_60_a_second() {
    assert_eq!(runs_in_one_second(16_000_000, 17_000_000), 59);
    assert_eq!(runs_in_one_second(16_000_000, 20_000_000), 50);
}

#[test]
fn a_frame_inside_its_16_ms_interval_keeps_the_grid_cadence() {
    assert_eq!(runs_in_one_second(16_000_000, 12_000_000), 63);
}

#[test]
fn a_continuous_node_declaring_no_interval_follows_the_projects_beat() {
    assert_eq!(
        ContinuousPace::of(0, ProjectBeat::DEFAULT),
        ContinuousPace::TheProjectsBeat(ProjectBeat::DEFAULT.into())
    );
    assert_eq!(
        ContinuousPace::of(1_000, ProjectBeat::DEFAULT),
        ContinuousPace::Interval {
            interval_ns: 1_000_000_000
        }
    );
}

#[test]
fn a_node_on_the_beat_starts_on_the_tick_fallen_and_runs_on_each_tick_after() {
    let beat = ProjectBeat::DEFAULT;
    let mut schedule =
        ContinuousSchedule::starting_at(ContinuousPace::TheProjectsBeat(beat.into()), 20_000_000);
    assert_eq!(schedule.deadline_ns(), beat.pace_ns_of_tick(1));
    for tick in 2..10 {
        assert_eq!(
            schedule.after_a_run_ended_at(schedule.deadline_ns() + 4_000_000),
            0
        );
        assert_eq!(schedule.deadline_ns(), beat.pace_ns_of_tick(tick));
    }
    assert_eq!(schedule.ticks_skipped(), 0);
}

#[test]
fn a_node_on_the_beat_whose_run_goes_past_ticks_skips_and_counts_them() {
    let beat = ProjectBeat::DEFAULT;
    let mut schedule =
        ContinuousSchedule::starting_at(ContinuousPace::TheProjectsBeat(beat.into()), 0);
    // A run of 40 ms from tick 0 ends inside tick 2: tick 1 is skipped and
    // tick 2 runs at once, never tick 1 late.
    assert_eq!(schedule.after_a_run_ended_at(40_000_000), 1);
    assert_eq!(schedule.deadline_ns(), beat.pace_ns_of_tick(2));
    assert_eq!(
        schedule.after_a_run_ended_at(beat.pace_ns_of_tick(2) + 1),
        0
    );
    assert_eq!(schedule.deadline_ns(), beat.pace_ns_of_tick(3));
    assert_eq!(schedule.ticks_skipped(), 1);
}

/// Every node on the project's beat runs on the same ticks, wherever on the
/// beat it starts, so two continuous nodes are in phase with no drift.
///
/// Fail-without-fix: on a private grid of `start + k × 16 ms` the two nodes
/// below run 8 ms apart forever, and 62.5 times a second against a 60 Hz beat.
#[test]
fn two_nodes_on_the_beat_run_on_the_same_ticks_whenever_each_started() {
    let beat = ProjectBeat::DEFAULT;
    let deadlines_of_a_node_starting_at = |start_ns: i64| {
        let mut schedule = ContinuousSchedule::starting_at(ContinuousPace::of(0, beat), start_ns);
        let mut deadlines = Vec::new();
        while deadlines.len() < 600 {
            deadlines.push(schedule.deadline_ns());
            schedule.after_a_run_ended_at(schedule.deadline_ns() + 1_000_000);
        }
        deadlines
    };
    let early = deadlines_of_a_node_starting_at(0);
    let late = deadlines_of_a_node_starting_at(beat.pace_ns_of_tick(10) + 8_000_000);
    assert!(
        early[10..] == late[..590],
        "the two nodes ran out of phase: {:?} against {:?}",
        &early[10..13],
        &late[..3]
    );
    assert_eq!(*early.last().unwrap(), beat.pace_ns_of_tick(599));
    assert_eq!(beat.pace_ns_of_tick(600), 10_000_000_000);
}
