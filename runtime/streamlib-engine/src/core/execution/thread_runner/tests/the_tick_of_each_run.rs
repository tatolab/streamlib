// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The tick a node reads while each continuous run lasts.

use super::*;
use crate::core::execution::continuous_schedule::{TickOfARun, tick_of_the_run_in_progress};

/// A continuous node on the beat reads, in each run, the tick it is for: its exact pace time and
/// the time since the node's previous run was due, the first run's being one period.
///
/// Fail-without-fix: with no tick set around `process`, every run reads `None`.
#[test]
fn each_run_on_the_beat_reads_its_tick_and_the_time_since_the_one_before() {
    let (mut shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
    let shutdown_receiver = shutdown_channel
        .take_receiver()
        .expect("a fresh shutdown channel holds its receiver");
    let project_clock = Arc::new(ProjectClock::starting_now(
        crate::core::context::ProjectClockSpec::real(),
    ));
    let ticks_read: Arc<Mutex<Vec<Option<TickOfARun>>>> = Arc::new(Mutex::new(Vec::new()));
    let ticks_read_by_the_loop = Arc::clone(&ticks_read);
    let project_clock_of_the_loop = Arc::clone(&project_clock);
    let loop_thread = std::thread::spawn(move || {
        let node = Arc::new(Mutex::new(a_mock_output_only_node()));
        let step_progress = StepProgressOfOneNode::default();
        let clock = &*project_clock_of_the_loop;
        let mut host = NodeSchedulingLoopHostOnAnEngineThread {
            node: &node,
            shutdown_rx: &shutdown_receiver,
            shutdown_wake_fd: Some(shutdown_wake_fd),
            project_clock: clock,
            step_progress: &step_progress,
            process: |_| {
                ticks_read_by_the_loop
                    .lock()
                    .push(tick_of_the_run_in_progress());
            },
        };
        run_continuous_scheduling_loop_on_its_project_clock(&mut host, clock, 0);
    });

    std::thread::sleep(Duration::from_millis(300));
    shutdown_channel.signal_shutdown();
    loop_thread
        .join()
        .expect("the scheduling loop must not panic");

    let beat = project_clock.beat();
    let ticks: Vec<TickOfARun> = ticks_read
        .lock()
        .iter()
        .map(|tick| tick.expect("every continuous run reads the tick it is for"))
        .collect();
    assert!(ticks.len() >= 5, "ran only {} times", ticks.len());
    assert_eq!(ticks[0].dt_ns, beat.period_ns_rounded());
    for tick in &ticks {
        assert_eq!(tick.pace_ns, beat.pace_ns_of_tick(tick.index));
    }
    for pair in ticks.windows(2) {
        assert_eq!(pair[1].dt_ns, pair[1].pace_ns - pair[0].pace_ns);
        assert_eq!(
            pair[1].ticks_skipped,
            (pair[1].index - pair[0].index - 1) as u64
        );
    }
    assert_eq!(tick_of_the_run_in_progress(), None);
}

/// A continuous node paced by real time keeps time of its own, even with no
/// interval, so its runs are on no tick of the project's beat and what it
/// writes carries none.
///
/// Fail-without-fix: count its ticks on the project's beat, and each run
/// names a beat tick its writes would carry.
#[test]
fn a_run_paced_by_real_time_is_on_no_tick_of_the_projects_beat() {
    let (mut shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
    let shutdown_receiver = shutdown_channel
        .take_receiver()
        .expect("a fresh shutdown channel holds its receiver");
    let beat_ticks_read: Arc<Mutex<Vec<Option<i64>>>> = Arc::new(Mutex::new(Vec::new()));
    let beat_ticks_read_by_the_loop = Arc::clone(&beat_ticks_read);
    let loop_thread = std::thread::spawn(move || {
        let node = Arc::new(Mutex::new(a_mock_output_only_node()));
        let project_clock =
            ProjectClock::starting_now(crate::core::context::ProjectClockSpec::real());
        let step_progress = StepProgressOfOneNode::default();
        let mut host = NodeSchedulingLoopHostOnAnEngineThread {
            node: &node,
            shutdown_rx: &shutdown_receiver,
            shutdown_wake_fd: Some(shutdown_wake_fd),
            project_clock: &project_clock,
            step_progress: &step_progress,
            process: |_| {
                beat_ticks_read_by_the_loop.lock().push(
                    crate::core::execution::continuous_schedule::beat_tick_of_the_run_in_progress(),
                );
            },
        };
        run_continuous_scheduling_loop_on_real_time(&mut host, 0);
    });

    std::thread::sleep(Duration::from_millis(200));
    shutdown_channel.signal_shutdown();
    loop_thread
        .join()
        .expect("the scheduling loop must not panic");

    let beat_ticks_read = beat_ticks_read.lock();
    assert!(
        beat_ticks_read.len() >= 3,
        "ran only {} times",
        beat_ticks_read.len()
    );
    assert!(
        beat_ticks_read.iter().all(Option::is_none),
        "a run paced by real time names no beat tick: {beat_ticks_read:?}"
    );
}
