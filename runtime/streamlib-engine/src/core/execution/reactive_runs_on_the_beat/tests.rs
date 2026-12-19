// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const SILENT_AFTER: i64 = TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR;

/// What a node runs on next, its links having brought
/// `newest_beat_tick_of_each_link` while the beat is at `current_beat_tick`.
fn runs_on_next(
    newest_beat_tick_of_each_link: impl IntoIterator<Item = Option<i64>>,
    current_beat_tick: i64,
    last_tick_run: Option<i64>,
) -> WhatAFollowerRunsOnNext {
    what_a_follower_runs_on_next(
        newest_beat_ticks_of_the_live_links(
            newest_beat_tick_of_each_link,
            the_oldest_live_beat_tick(current_beat_tick),
        ),
        last_tick_run,
    )
}

#[test]
fn a_node_runs_on_the_tick_every_live_link_has_brought() {
    assert_eq!(
        runs_on_next([Some(7), Some(7)], 7, Some(6)),
        WhatAFollowerRunsOnNext::TheTick(7)
    );
}

#[test]
fn a_node_waits_for_the_link_behind_while_it_is_live() {
    assert_eq!(
        runs_on_next([Some(7), Some(6)], 7, Some(6)),
        WhatAFollowerRunsOnNext::NothingYet {
            a_link_brought_a_newer_tick: true
        }
    );
}

#[test]
fn a_node_never_runs_a_tick_twice() {
    assert_eq!(
        runs_on_next([Some(7), Some(7)], 8, Some(7)),
        WhatAFollowerRunsOnNext::NothingYet {
            a_link_brought_a_newer_tick: false
        }
    );
}

/// An upstream that skipped tick 8 brings tick 9 next: the node runs on 9, and
/// 8 is skipped rather than waited for.
#[test]
fn a_tick_an_upstream_skipped_is_passed_over_once_it_brings_a_later_one() {
    assert_eq!(
        runs_on_next([Some(9), Some(9)], 9, Some(7)),
        WhatAFollowerRunsOnNext::TheTick(9)
    );
}

/// A link that fell silent holds the node only while its newest tick is
/// within the bound of the beat; past it, the node runs on the others.
#[test]
fn a_link_that_fell_silent_holds_the_node_no_longer_than_the_bound() {
    let silent_since = 10;
    assert_eq!(
        runs_on_next(
            [Some(silent_since + 1), Some(silent_since)],
            silent_since + SILENT_AFTER,
            Some(silent_since)
        ),
        WhatAFollowerRunsOnNext::NothingYet {
            a_link_brought_a_newer_tick: true
        }
    );
    assert_eq!(
        runs_on_next(
            [Some(silent_since + SILENT_AFTER + 1), Some(silent_since)],
            silent_since + SILENT_AFTER + 1,
            Some(silent_since)
        ),
        WhatAFollowerRunsOnNext::TheTick(silent_since + SILENT_AFTER + 1)
    );
}

#[test]
fn a_node_whose_links_brought_no_tick_runs_on_whatever_arrives() {
    assert_eq!(
        runs_on_next([None, None], 3, None),
        WhatAFollowerRunsOnNext::WhateverArrives
    );
    assert_eq!(
        runs_on_next([Some(1)], 1 + SILENT_AFTER + 1, Some(1)),
        WhatAFollowerRunsOnNext::WhateverArrives
    );
}

#[test]
fn a_link_that_brought_nothing_yet_waits_on_no_one() {
    assert_eq!(
        runs_on_next([Some(4), None], 4, None),
        WhatAFollowerRunsOnNext::TheTick(4)
    );
}

#[test]
fn the_live_links_fold_to_the_tick_every_one_brought_and_the_newest_any_did() {
    assert_eq!(
        newest_beat_ticks_of_the_live_links([Some(9), None, Some(7), Some(2)], 5),
        Some(NewestBeatTicksOfTheLiveLinks {
            every_live_link_brought: 7,
            newest_any_brought: 9,
        })
    );
    assert_eq!(
        newest_beat_ticks_of_the_live_links([Some(2), None], 5),
        None
    );
}

#[test]
fn only_a_run_or_a_drain_is_a_run() {
    assert!(WhatThisLookFound::RunOnTheTick(3, a_beat_on_its_timer()).is_a_run());
    assert!(WhatThisLookFound::DrainOnTheTick(3, a_beat_on_its_timer()).is_a_run());
    assert!(WhatThisLookFound::RunOnWhatArrived.is_a_run());
    assert!(!WhatThisLookFound::WaitOnALinkBehind.is_a_run());
    assert!(!WhatThisLookFound::WaitWithAnInputQueued.is_a_run());
    assert!(!WhatThisLookFound::Wait.is_a_run());
    assert!(!WhatThisLookFound::FollowTheSteps.is_a_run());
}

fn a_beat_on_its_timer() -> ProjectBeatAsItIsDriven {
    ProjectBeatAsItIsDriven::by_its_timer_from_pace_time_zero(ProjectBeat::DEFAULT)
}

const PERIOD_NS: i64 = 16_666_667;

/// A beat a camera's frames drive, the newest frame's tick `newest_index` captured at
/// `newest_pace_ns`.
fn a_beat_driven_by_device_frames(
    newest_index: i64,
    newest_pace_ns: i64,
) -> ProjectBeatAsItIsDriven {
    use crate::core::context::{DeviceFrameAnchor, ProjectBeatTick};
    let anchor = DeviceFrameAnchor {
        tick: ProjectBeatTick {
            index: 0,
            pace_ns: 0,
        },
        device_frame_sequence: 0,
    };
    let driven = a_beat_on_its_timer().anchored_on_a_device_frame(anchor);
    (1..=newest_index).fold(driven, |driven, index| {
        let pace_ns = if index == newest_index {
            newest_pace_ns
        } else {
            index * PERIOD_NS
        };
        driven
            .with_the_tick_of_a_device_frame_published(ProjectBeatTick { index, pace_ns })
            .expect("a newer tick is published")
    })
}

/// A clock that answers the beat a test sets, and a host that publishes the tick a test sets
/// once a run waits for it, recording the tick of each run.
struct ABeatAFollowerRunsOn {
    driven: ProjectBeatAsItIsDriven,
    published_once_waited_for: Option<ProjectBeatAsItIsDriven>,
    ticks_run: Vec<crate::core::execution::continuous_schedule::TickOfARun>,
}

struct ItsClock(std::rc::Rc<std::cell::RefCell<ABeatAFollowerRunsOn>>);
struct ItsHost(std::rc::Rc<std::cell::RefCell<ABeatAFollowerRunsOn>>);

impl ClockANodeSchedulingLoopPacesOn for ItsClock {
    fn pace_now_ns(&self) -> i64 {
        0
    }

    fn machine_ns_until(&self, deadline_ns: i64) -> i64 {
        deadline_ns
    }

    fn runs_behind_the_step_barrier(&self) -> bool {
        false
    }

    fn beat(&self) -> ProjectBeat {
        self.0.borrow().driven.beat
    }

    fn beat_as_it_is_driven(&self) -> ProjectBeatAsItIsDriven {
        self.0.borrow().driven
    }
}

impl NodeSchedulingLoopHost for ItsHost {
    fn process(&mut self, _counted_on_the_step_ledger: bool) {
        self.0.borrow_mut().ticks_run.push(
            crate::core::execution::continuous_schedule::tick_of_the_run_in_progress()
                .expect("a run on a tick"),
        );
    }

    fn note_step_finished(&mut self, _step_index: u64) {}

    fn input_mailboxes(&self) -> Option<std::sync::Arc<crate::iceoryx2::InputMailboxesInner>> {
        None
    }

    fn output_writer(&self) -> Option<std::sync::Arc<crate::iceoryx2::OutputWriterInner>> {
        None
    }

    #[cfg(unix)]
    fn control_arrival_fd(&self) -> Option<std::os::fd::RawFd> {
        None
    }

    fn take_arrived_control(&mut self) -> NodeSchedulingLoopControl {
        NodeSchedulingLoopControl::KeepRunning
    }

    fn take_the_control_its_fd_announced(&mut self) -> NodeSchedulingLoopControl {
        NodeSchedulingLoopControl::KeepRunning
    }

    fn after_a_signal_interrupted_a_wait(&mut self) -> NodeSchedulingLoopControl {
        NodeSchedulingLoopControl::KeepRunning
    }

    fn wait_on_the_machine_clock_or_a_control(
        &mut self,
        _machine_wait: Duration,
    ) -> NodeSchedulingLoopControl {
        NodeSchedulingLoopControl::KeepRunning
    }

    fn wait_for_a_step_opened_after(
        &mut self,
        _after: Option<u64>,
        _longest_wait: Duration,
    ) -> Option<u64> {
        None
    }

    fn wait_for_a_beat_tick_published_after(
        &mut self,
        after: Option<i64>,
        _longest_wait: Duration,
    ) -> BeatTickPublishedAfter {
        let mut world = self.0.borrow_mut();
        if let Some(published) = world.published_once_waited_for.take() {
            world.driven = published;
        }
        world.driven.beat_tick_published_after(after)
    }
}

fn a_follower_on(
    driven: ProjectBeatAsItIsDriven,
    published_once_waited_for: Option<ProjectBeatAsItIsDriven>,
) -> (
    std::rc::Rc<std::cell::RefCell<ABeatAFollowerRunsOn>>,
    ItsClock,
    ItsHost,
) {
    let world = std::rc::Rc::new(std::cell::RefCell::new(ABeatAFollowerRunsOn {
        driven,
        published_once_waited_for,
        ticks_run: Vec::new(),
    }));
    let clock = ItsClock(std::rc::Rc::clone(&world));
    let host = ItsHost(std::rc::Rc::clone(&world));
    (world, clock, host)
}

/// A camera's frame of tick 11 reaches the follower before the engine publishes the tick: the
/// run waits for the publish and is timed by the frame's capture.
///
/// Fail-without-fix: run as the frame arrives, and the run's time is the newest tick's plus one
/// period, not its frame's capture.
#[test]
fn a_followers_run_on_a_frames_tick_not_yet_published_waits_for_it_and_takes_its_time() {
    let the_frames_capture_ns = 11 * PERIOD_NS + 3_000_000;
    let chosen = a_beat_driven_by_device_frames(10, 10 * PERIOD_NS);
    let published = chosen
        .with_the_tick_of_a_device_frame_published(crate::core::context::ProjectBeatTick {
            index: 11,
            pace_ns: the_frames_capture_ns,
        })
        .expect("tick 11 is newer");
    let (world, clock, mut host) = a_follower_on(chosen, Some(published));
    let mut runs = ReactiveRunsOnTheBeat::default();

    runs.run(
        Some(WhatThisLookFound::RunOnTheTick(11, chosen)),
        &mut host,
        &clock,
    );

    let ticks_run = &world.borrow().ticks_run;
    assert_eq!(ticks_run.len(), 1);
    assert_eq!(ticks_run[0].index, 11);
    assert_eq!(ticks_run[0].pace_ns, the_frames_capture_ns);
}

/// The follower chose the camera's tick 11, and the beat passes to its timer before the run:
/// the run keeps the frame's capture as its time.
///
/// Fail-without-fix: time the run by the beat as the run starts, and tick 11 is placed on the
/// timer's grid, a time the frame never had.
#[test]
fn a_followers_run_on_a_frames_tick_keeps_its_time_once_the_timer_drives_the_beat() {
    let the_frames_capture_ns = 11 * PERIOD_NS + 3_000_000;
    let chosen = a_beat_driven_by_device_frames(11, the_frames_capture_ns);
    let on_its_timer = chosen
        .handed_to_its_timer_after_its_source_fell_silent(None, 40 * PERIOD_NS)
        .expect("device frames drive the beat");
    let (world, clock, mut host) = a_follower_on(on_its_timer, None);
    let mut runs = ReactiveRunsOnTheBeat::default();

    runs.run(
        Some(WhatThisLookFound::RunOnTheTick(11, chosen)),
        &mut host,
        &clock,
    );

    let ticks_run = &world.borrow().ticks_run;
    assert_eq!(ticks_run[0].pace_ns, the_frames_capture_ns);
}

/// The follower runs on the camera's tick 10, then again on it to take what an in-order port
/// still holds: the second run's `dt` is zero, as no time passed between them, and the next
/// tick's spans one period.
///
/// Fail-without-fix: count at least one tick between two runs on device frames, and the run
/// again on tick 10 moves a period, so motion runs ahead on every drain.
#[test]
fn a_followers_run_again_on_the_same_frames_tick_spans_no_time() {
    let driven = a_beat_driven_by_device_frames(11, 11 * PERIOD_NS);
    let (world, clock, mut host) = a_follower_on(driven, None);
    let mut runs = ReactiveRunsOnTheBeat::default();

    runs.run(
        Some(WhatThisLookFound::RunOnTheTick(10, driven)),
        &mut host,
        &clock,
    );
    runs.run(
        Some(WhatThisLookFound::DrainOnTheTick(10, driven)),
        &mut host,
        &clock,
    );
    runs.run(
        Some(WhatThisLookFound::RunOnTheTick(11, driven)),
        &mut host,
        &clock,
    );

    let dts: Vec<i64> = world
        .borrow()
        .ticks_run
        .iter()
        .map(|tick| tick.dt_ns)
        .collect();
    let period_ns = driven.beat.period_ns_rounded();
    assert_eq!(dts, vec![period_ns, 0, period_ns]);
}
