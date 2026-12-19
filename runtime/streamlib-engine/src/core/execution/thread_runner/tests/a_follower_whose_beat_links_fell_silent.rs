// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A reactive node following the beat, with an input queued while its beat
//! inbound links bring nothing newer, runs on that input soon after the links
//! fall silent, though no arrival announces the silence.

use super::*;
use crate::core::context::{ProjectBeat, ProjectClockSpec};
use crate::core::execution::node_scheduling_loop::REACTIVE_WAIT_BOUND;
use crate::core::execution::reactive_runs_on_the_beat::TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR;

/// A hundred ticks a second, so the links fall silent well inside the
/// reactive loop's ordinary bounded wait.
const BEAT: ProjectBeat = match ProjectBeat::new(100, 1) {
    Some(beat) => beat,
    None => panic!("a hundred ticks a second is a beat"),
};

/// The longest the queued input may wait after it arrives: the ticks a silent
/// link is waited on, a tick to look again, and room for a loaded machine,
/// still well short of the loop's ordinary bounded wait.
const LONGEST_THE_QUEUED_INPUT_MAY_WAIT: Duration = Duration::from_millis(250);

/// Fail-without-fix: with nothing new arriving, the loop sleeps out its
/// ordinary bounded wait of 500 ms before it looks again and finds its one
/// beat inbound link silent, so the queued input waits that long.
#[test]
fn an_input_queued_while_the_beat_links_bring_nothing_newer_runs_once_they_fall_silent() {
    assert!(
        Duration::from_nanos(
            (BEAT.period_ns_rounded() * (TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR + 2))
                as u64
        ) < LONGEST_THE_QUEUED_INPUT_MAY_WAIT
            && LONGEST_THE_QUEUED_INPUT_MAY_WAIT < REACTIVE_WAIT_BOUND
    );
    let iceoryx2_node = crate::iceoryx2::create_iceoryx2_node_for_this_test_process();
    let service = open_one_listener_event_service(&iceoryx2_node, "silent-beat-links");
    let notifier = service.notifier_builder().create().unwrap();
    let (node, mailboxes) = input_only_node_with_plain_port(Some(
        crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&service)
            .unwrap(),
    ));
    mailboxes.add_port("beat", 16, crate::iceoryx2::ReadMode::SkipToLatest);
    mailboxes.add_port("plain", 16, crate::iceoryx2::ReadMode::SkipToLatest);
    let link_into_beat = a_test_link_into(&mailboxes, "beat");
    let link_into_plain = a_test_link_into(&mailboxes, "plain");

    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::Real {
        beat: BEAT,
    }));
    let step_progress = Arc::new(StepProgressOfOneNode::default());
    step_progress.set_beat_inbound_link_ids(Arc::from(["L-test-beat".to_string()]));
    let runs: Arc<Mutex<Vec<(Option<i64>, Instant)>>> = Arc::default();
    let (mut shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
    let shutdown_receiver = shutdown_channel
        .take_receiver()
        .expect("a fresh shutdown channel holds its receiver");
    let loop_thread = std::thread::spawn({
        let (project_clock, step_progress, runs, mailboxes) = (
            Arc::clone(&project_clock),
            Arc::clone(&step_progress),
            Arc::clone(&runs),
            Arc::clone(&mailboxes),
        );
        move || {
            let mut host = NodeSchedulingLoopHostOnAnEngineThread {
                node: &node,
                shutdown_rx: &shutdown_receiver,
                shutdown_wake_fd: Some(shutdown_wake_fd),
                project_clock: &project_clock,
                step_progress: &step_progress,
                process: |_| {
                    let _ = mailboxes.read_raw("beat");
                    let _ = mailboxes.read_raw("plain");
                    runs.lock().push((
                        crate::core::execution::continuous_schedule::beat_tick_of_the_run_in_progress(),
                        Instant::now(),
                    ));
                },
            };
            run_reactive_scheduling_loop("Pfollower-of-silent-links", &mut host, &*project_clock);
        }
    });
    let runs_so_far = || runs.lock().len();
    let wait_for_runs = |count: usize| {
        let started = Instant::now();
        while runs_so_far() < count && started.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(1));
        }
    };

    std::thread::sleep(Duration::from_millis(50));
    let tick_written = BEAT.tick_at(project_clock.pace_now_ns()).index;
    link_into_beat.send_written_on_the_beat_tick(&one_frame_for_in1(), Some(tick_written));
    notifier.notify().unwrap();
    wait_for_runs(1);
    let queued_at = Instant::now();
    link_into_plain.send(&one_frame_for_in1());
    notifier.notify().unwrap();
    wait_for_runs(2);

    shutdown_channel.signal_shutdown();
    loop_thread
        .join()
        .expect("the scheduling loop must not panic");
    let runs = runs.lock().clone();
    assert_eq!(
        runs.first().map(|(tick, _)| *tick),
        Some(Some(tick_written)),
        "the follower runs first on the tick its one beat link brought: {runs:?}"
    );
    let (tick_of_the_run_on_the_queued_input, ran_at) = *runs
        .get(1)
        .unwrap_or_else(|| panic!("the queued input was never run on: {runs:?}"));
    assert_eq!(
        tick_of_the_run_on_the_queued_input, None,
        "once its beat link fell silent the follower runs on what arrived, on no tick"
    );
    let waited = ran_at.duration_since(queued_at);
    assert!(
        waited <= LONGEST_THE_QUEUED_INPUT_MAY_WAIT,
        "the input queued while the beat link brought nothing newer waited {waited:?}"
    );
}
