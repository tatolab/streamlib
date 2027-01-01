// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How many of 120 ticks a reactive node on the beat runs on, one of its links bringing every
//! tick and the other one tick in several.

use super::*;
use crate::core::context::ProjectClockSpec;
use crate::core::execution::continuous_schedule::beat_tick_of_the_run_in_progress;

const TICKS_WRITTEN: i64 = 120;

const MOST_TICKS_PASSED_OVER: i64 = 6;

/// The ticks a follower ran on, each counted from the first tick written, of
/// [`TICKS_WRITTEN`] of a 60 Hz beat its `steady` link brought every one of and its `partner`
/// link every `partner_writes_every`th, the first of all included.
fn the_ticks_a_follower_ran_on(partner_writes_every: i64) -> Vec<i64> {
    let iceoryx2_node = crate::iceoryx2::create_iceoryx2_node_for_this_test_process();
    let service = open_one_listener_event_service(
        &iceoryx2_node,
        &format!("partner-every-{partner_writes_every}"),
    );
    let notifier = service.notifier_builder().create().unwrap();
    let (node, mailboxes) = input_only_node_with_plain_port(Some(
        crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&service)
            .unwrap(),
    ));
    mailboxes.add_port("steady", 16, crate::iceoryx2::ReadMode::SkipToLatest);
    mailboxes.add_port("partner", 16, crate::iceoryx2::ReadMode::SkipToLatest);
    let steady_link = a_test_link_into(&mailboxes, "steady");
    let partner_link = a_test_link_into(&mailboxes, "partner");

    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::real()));
    let beat = project_clock.beat();
    let step_progress = Arc::new(StepProgressOfOneNode::default());
    step_progress.set_beat_inbound_link_ids(Arc::from([
        "L-test-steady".to_string(),
        "L-test-partner".to_string(),
    ]));
    let ticks_run_on: Arc<Mutex<Vec<Option<i64>>>> = Arc::default();
    let (mut shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
    let shutdown_receiver = shutdown_channel
        .take_receiver()
        .expect("a fresh shutdown channel holds its receiver");
    let loop_thread = std::thread::spawn({
        let (project_clock, ticks_run_on) = (Arc::clone(&project_clock), Arc::clone(&ticks_run_on));
        move || {
            let mut host = NodeSchedulingLoopHostOnAnEngineThread {
                node: &node,
                shutdown_rx: &shutdown_receiver,
                shutdown_wake_fd: Some(shutdown_wake_fd),
                project_clock: &project_clock,
                step_progress: &step_progress,
                process: |_| {
                    let _ = mailboxes.read_raw("steady");
                    let _ = mailboxes.read_raw("partner");
                    ticks_run_on.lock().push(beat_tick_of_the_run_in_progress());
                },
            };
            run_reactive_scheduling_loop("Pfollower-of-two-links", &mut host, &*project_clock);
        }
    });

    let the_beat_reaches = |tick: i64| {
        while beat.tick_at(project_clock.pace_now_ns()).index < tick {
            std::thread::sleep(Duration::from_micros(500));
        }
    };
    let first_tick = beat.tick_at(project_clock.pace_now_ns()).index + 3;
    for ticks_in in 0..TICKS_WRITTEN {
        let tick = first_tick + ticks_in;
        the_beat_reaches(tick);
        if ticks_in % partner_writes_every == 0 {
            partner_link.send_written_on_the_beat_tick(&one_frame_for_in1(), Some(tick));
        }
        steady_link.send_written_on_the_beat_tick(&one_frame_for_in1(), Some(tick));
        notifier.notify().unwrap();
    }
    the_beat_reaches(first_tick + TICKS_WRITTEN);
    shutdown_channel.signal_shutdown();
    loop_thread
        .join()
        .expect("the scheduling loop must not panic");
    let mut ticks_run_on: Vec<i64> = ticks_run_on
        .lock()
        .iter()
        .map(|tick| tick.expect("a run while a beat link is live is on a tick") - first_tick)
        .collect();
    ticks_run_on.dedup();
    ticks_run_on
}

/// A partner slower than the beat never holds a follower to its own rate. The few runs the bound
/// lets go are a late thread's, on a busy machine, and the ticks it takes to judge the partner.
///
/// Fail-without-fix: partners every 2, 3, 4 and 60 ticks left 60, 40, 30 and 113 runs of 120.
#[test]
fn a_follower_runs_on_nearly_every_tick_however_few_its_partner_brings() {
    let runs: Vec<(i64, Vec<i64>)> = std::thread::scope(|scope| {
        [1, 2, 3, 4, 60]
            .map(|every| {
                (
                    every,
                    scope.spawn(move || the_ticks_a_follower_ran_on(every)),
                )
            })
            .into_iter()
            .map(|(every, follower)| (every, follower.join().expect("the follower runs")))
            .collect()
    });
    for (every, ticks) in runs {
        let passed_over = TICKS_WRITTEN - i64::try_from(ticks.len()).unwrap();
        println!(
            "partner every {every} tick(s): {passed_over} of {TICKS_WRITTEN} ticks passed over"
        );
        assert!(
            passed_over <= MOST_TICKS_PASSED_OVER,
            "with a partner every {every} ticks it ran only on {ticks:?}"
        );
    }
}
