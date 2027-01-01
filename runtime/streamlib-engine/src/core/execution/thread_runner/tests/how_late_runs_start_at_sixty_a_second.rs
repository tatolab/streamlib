// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How far each run of a continuous node starts from its place on the beat.

use super::*;

const BEATS_A_SECOND: f64 = 60.0;

const RUNS_MEASURED: usize = 180;

/// Half the 15.6 ms tick a Windows wait ends on unless asked for better.
const LATEST_THE_MIDDLE_RUN_STARTS: Duration = Duration::from_millis(7);

/// The start `percent` of the runs are no later than, each counted from the earliest one's place
/// on the grid of beats.
fn lateness_at_percent(run_starts: &[Instant], percent: usize) -> Duration {
    let ms_off_the_grid: Vec<f64> = run_starts
        .iter()
        .map(|start| {
            let beats = (*start - run_starts[0]).as_secs_f64() * BEATS_A_SECOND;
            (beats - beats.round()) / BEATS_A_SECOND * 1_000.0
        })
        .collect();
    let earliest = ms_off_the_grid.iter().copied().fold(f64::MAX, f64::min);
    let mut lateness_ms: Vec<f64> = ms_off_the_grid.iter().map(|ms| ms - earliest).collect();
    lateness_ms.sort_by(f64::total_cmp);
    Duration::from_secs_f64(lateness_ms[(lateness_ms.len() - 1) * percent / 100] / 1_000.0)
}

/// Fail-without-fix: have the loop wait on its shutdown channel on Windows, in a process that
/// asked for no finer tick, and its runs start on the system tick.
#[test]
#[ignore = "a measurement a busy machine fails: run it alone, by name"]
fn a_node_on_every_beat_starts_its_runs_near_the_beat() {
    crate::core::execution::keep_this_process_at_its_full_rate_in_the_background()
        .expect("the process keeps its rate, as every process that runs nodes does");
    let (node, _mailboxes) = input_only_node_with_plain_port(None);
    let (mut shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
    let shutdown_rx = shutdown_channel
        .take_receiver()
        .expect("the shutdown channel's receiver");
    let project_clock = ProjectClock::starting_now(crate::core::context::ProjectClockSpec::real());
    let step_progress = StepProgressOfOneNode::default();
    let mut run_starts: Vec<Instant> = Vec::with_capacity(RUNS_MEASURED);
    let mut host = NodeSchedulingLoopHostOnAnEngineThread {
        node: &node,
        shutdown_rx: &shutdown_rx,
        shutdown_wake_fd: Some(shutdown_wake_fd),
        project_clock: &project_clock,
        step_progress: &step_progress,
        process: |_| {
            run_starts.push(Instant::now());
            if run_starts.len() == RUNS_MEASURED {
                shutdown_channel.signal_shutdown();
            }
        },
    };

    run_continuous_scheduling_loop_on_real_time(&mut host, 0);

    let [_starts_before_its_first_beat, runs_on_the_beat @ ..] = run_starts.as_slice() else {
        panic!("the loop never ran");
    };
    let [middle, ninety_ninth, latest] =
        [50, 99, 100].map(|percent| lateness_at_percent(runs_on_the_beat, percent));
    println!("late by {middle:?} at the middle, {ninety_ninth:?} at 99%, {latest:?} at most");
    assert!(middle < LATEST_THE_MIDDLE_RUN_STARTS, "{middle:?}");
}
