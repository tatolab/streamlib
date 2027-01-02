// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::execution::readable_wake_descriptor::RawWaitedDescriptor;

const SILENT_AFTER: i64 = TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR;

/// The ticks a link that brought `ticks`, in order, brought; `None` for none.
fn a_link_that_brought(ticks: &[i64]) -> Option<BeatTicksALinkBrought> {
    ticks.iter().fold(None, |brought, &tick| {
        Some(BeatTicksALinkBrought::brought_so_far_and_tick(
            brought, tick,
        ))
    })
}

/// `brought`, the oldest tick it holds the link's first.
fn since_its_first(brought: BeatTicksALinkBrought) -> BeatTicksALinkBroughtSinceItsFirst {
    BeatTicksALinkBroughtSinceItsFirst {
        brought,
        first_brought: brought.newest
            - i64::from(63 - brought.brought_back_from_the_newest.leading_zeros()),
    }
}

/// What a node runs on next, its links having brought the ticks of
/// `beat_ticks_each_link_brought` while the beat is at `current_beat_tick`.
fn runs_on_next_after_ticks(
    beat_ticks_each_link_brought: &[&[i64]],
    current_beat_tick: i64,
    last_tick_run: Option<i64>,
) -> WhatAFollowerRunsOnNext {
    runs_on_next_after(
        beat_ticks_each_link_brought
            .iter()
            .map(|ticks| a_link_that_brought(ticks)),
        current_beat_tick,
        last_tick_run,
    )
}

/// What a node runs on next, its links having brought only their newest ticks,
/// `newest_beat_tick_of_each_link`, while the beat is at `current_beat_tick`.
fn runs_on_next(
    newest_beat_tick_of_each_link: impl IntoIterator<Item = Option<i64>>,
    current_beat_tick: i64,
    last_tick_run: Option<i64>,
) -> WhatAFollowerRunsOnNext {
    runs_on_next_after(
        newest_beat_tick_of_each_link
            .into_iter()
            .map(|newest| newest.map(BeatTicksALinkBrought::only)),
        current_beat_tick,
        last_tick_run,
    )
}

fn runs_on_next_after(
    beat_ticks_each_link_brought: impl IntoIterator<Item = Option<BeatTicksALinkBrought>>,
    current_beat_tick: i64,
    last_tick_run: Option<i64>,
) -> WhatAFollowerRunsOnNext {
    what_a_follower_runs_on_next(
        beat_ticks_the_live_links_brought(
            beat_ticks_each_link_brought
                .into_iter()
                .map(|brought| brought.map(since_its_first)),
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

/// What a node that last ran on tick 10 runs on next as the beat is at each tick of
/// `looked_at`, its links having brought by then the ticks beside it.
fn runs_on_next_as_the_beat_goes_on(
    looked_at: &[(i64, &[&[i64]])],
) -> Vec<WhatAFollowerRunsOnNext> {
    let mut runs = ReactiveRunsOnTheBeat {
        last_run_on_the_beat: Some(ProjectBeatTick {
            index: 10,
            pace_ns: 10 * PERIOD_NS,
        }),
        ..ReactiveRunsOnTheBeat::default()
    };
    looked_at
        .iter()
        .map(|(current_beat_tick, each_link_brought)| {
            let live =
                runs.what_the_links_waited_for_brought(*current_beat_tick, |oldest_live_tick| {
                    beat_ticks_the_live_links_brought(
                        each_link_brought
                            .iter()
                            .map(|ticks| a_link_that_brought(ticks).map(since_its_first)),
                        oldest_live_tick,
                    )
                });
            what_a_follower_runs_on_next(live, Some(10))
        })
        .collect()
}

/// A frame that took five ticks to make reaches one link, and a moment later the other: a node
/// that blurs a picture by its motion runs once both are there.
///
/// Fail-without-fix: the link behind, its newest tick by then too old to be live, was not waited
/// on, and the node ran on the motion alone, then never on the picture.
#[test]
fn a_link_is_waited_for_from_when_another_goes_ahead_of_it_however_late_the_frame() {
    let waits = WhatAFollowerRunsOnNext::NothingYet {
        a_link_brought_a_newer_tick: true,
    };
    let (before, after): (&[i64], &[i64]) = (&[8, 10], &[8, 10, 12]);
    assert_eq!(
        runs_on_next_as_the_beat_goes_on(&[
            (17, &[after, before]),
            (18, &[after, before]),
            (18, &[after, after]),
        ]),
        [waits, waits, WhatAFollowerRunsOnNext::TheTick(12)]
    );
}

/// A link that stopped holds the node as long after another went ahead of it as before, and no
/// longer with each newer tick the other brings.
#[test]
fn a_link_that_stopped_is_waited_for_no_longer_with_each_tick_another_brings() {
    let stopped: &[i64] = &[9, 10];
    let goes_on: Vec<i64> = (9..=10 + SILENT_AFTER + 1).collect();
    let looked_at: Vec<(i64, [&[i64]; 2])> = (11..=10 + SILENT_AFTER + 1)
        .map(|tick| {
            (
                tick,
                [&goes_on[..usize::try_from(tick - 8).unwrap()], stopped],
            )
        })
        .collect();
    let looked_at: Vec<(i64, &[&[i64]])> = looked_at
        .iter()
        .map(|(tick, brought)| (*tick, &brought[..]))
        .collect();
    let found = runs_on_next_as_the_beat_goes_on(&looked_at);
    let (runs, waits) = found.split_last().expect("one look a tick");
    assert!(
        waits
            .iter()
            .all(|found| matches!(found, WhatAFollowerRunsOnNext::NothingYet { .. }))
    );
    assert_eq!(
        *runs,
        WhatAFollowerRunsOnNext::TheTick(10 + SILENT_AFTER + 1)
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

/// Fail-without-fix: the quicker upstream has brought tick 8 and the slower,
/// which skipped 8, brought 9 first, so the node ran on 8, a tick the slower
/// never brought.
#[test]
fn a_tick_one_link_passed_over_is_skipped_while_another_is_behind() {
    assert_eq!(
        runs_on_next_after_ticks(&[&[7, 8], &[7, 9]], 9, Some(7)),
        WhatAFollowerRunsOnNext::NothingYet {
            a_link_brought_a_newer_tick: true
        }
    );
    assert_eq!(
        runs_on_next_after_ticks(&[&[7, 8, 9], &[7, 9]], 9, Some(7)),
        WhatAFollowerRunsOnNext::TheTick(9)
    );
}

/// Of the ticks since its last run, the node runs on the newest every live link
/// brought, past one the link ahead passed over.
#[test]
fn a_node_runs_on_the_newest_tick_every_link_keeping_pace_brought() {
    assert_eq!(
        runs_on_next_after_ticks(&[&[5, 6, 7, 8], &[5, 6, 7, 9]], 9, Some(5)),
        WhatAFollowerRunsOnNext::TheTick(7)
    );
}

/// Two links that take turns run the node on each tick either brings, and wait for neither.
#[test]
fn links_that_share_no_tick_run_the_node_on_each_tick_either_brings() {
    let evens: &[i64] = &[4, 6, 8, 10];
    let odds: &[i64] = &[5, 7, 9];
    assert_eq!(
        runs_on_next_after_ticks(&[evens, odds], 10, Some(9)),
        WhatAFollowerRunsOnNext::TheTick(10)
    );
    assert_eq!(
        runs_on_next_after_ticks(&[evens, &[5, 7, 9, 11]], 11, Some(10)),
        WhatAFollowerRunsOnNext::TheTick(11)
    );
}

/// A link that brings one tick in two, or one a second, is not waited on, on a tick it brings or
/// any other.
///
/// Fail-without-fix: waited on while it was live, it took the node's runs down to its own.
#[test]
fn a_link_that_brings_fewer_ticks_than_another_holds_the_node_to_none() {
    let every_tick: Vec<i64> = (0..=60).collect();
    let every_second: Vec<i64> = (0..60).step_by(2).collect();
    for slow in [&every_second[..], &[0, 59]] {
        assert_eq!(
            runs_on_next_after_ticks(&[&every_tick, slow], 60, Some(59)),
            WhatAFollowerRunsOnNext::TheTick(60)
        );
    }
}

/// Links as slow as each other, and one that brings every tick late, are still waited on, so the
/// node reads what belongs to one moment.
#[test]
fn links_that_keep_pace_are_read_at_the_same_tick_however_slow_or_late() {
    let every_second: Vec<i64> = (0..=60).step_by(2).collect();
    assert_eq!(
        runs_on_next_after_ticks(&[&every_second, &every_second[..30]], 60, Some(58)),
        WhatAFollowerRunsOnNext::NothingYet {
            a_link_brought_a_newer_tick: true
        }
    );
    let every_tick: Vec<i64> = (0..=60).collect();
    assert_eq!(
        runs_on_next_after_ticks(&[&every_tick, &every_tick[..58]], 60, Some(56)),
        WhatAFollowerRunsOnNext::TheTick(57)
    );
}

/// A link that dropped two frames in a row is still waited on, and one at 50 fps beside a 60 fps
/// one is not, however few ticks before it passes one over.
#[test]
fn a_dropped_frame_or_two_keeps_a_link_waited_on_and_a_steadily_slower_one_is_not() {
    let every_tick: Vec<i64> = (0..=60).collect();
    let two_dropped: Vec<i64> = (0..60).filter(|tick| ![56, 57].contains(tick)).collect();
    assert_eq!(
        runs_on_next_after_ticks(&[&every_tick, &two_dropped], 60, Some(59)),
        WhatAFollowerRunsOnNext::NothingYet {
            a_link_brought_a_newer_tick: true
        }
    );
    let at_fifty_fps: Vec<i64> = (0..60).filter(|tick| tick % 6 != 5).collect();
    for newest in 45..59 {
        let brought_by_then = at_fifty_fps.partition_point(|tick| *tick <= newest);
        assert_eq!(
            runs_on_next_after_ticks(
                &[
                    &every_tick[..=usize::try_from(newest + 2).unwrap()],
                    &at_fifty_fps[..brought_by_then]
                ],
                newest + 2,
                Some(newest + 1)
            ),
            WhatAFollowerRunsOnNext::TheTick(newest + 2),
            "its newest tick being {newest}"
        );
    }
}

/// A link whose upstream was held up once, as one is on a busy machine while its project starts,
/// is waited on from then on, and one that passes two ticks over again and again is not.
///
/// Fail-without-fix: two ticks passed over in a link's first 32 left the node reading that link a
/// tick behind its others for the rest of them.
#[test]
fn a_link_held_up_once_as_it_starts_is_still_waited_on() {
    let every_tick: Vec<i64> = (0..=40).collect();
    let runs_on_next_with = |link: &[i64], newest: i64| {
        let brought_by_then = link.partition_point(|tick| *tick < newest);
        runs_on_next_after_ticks(
            &[
                &every_tick[..=usize::try_from(newest).unwrap()],
                &link[..brought_by_then],
            ],
            newest,
            Some(newest - 1),
        )
    };
    let held_up_once: Vec<i64> = (0..=40).filter(|tick| ![1, 2].contains(tick)).collect();
    let one_in_three: Vec<i64> = (0..=40).step_by(3).collect();
    for newest in 8..40 {
        assert_eq!(
            runs_on_next_with(&held_up_once, newest),
            WhatAFollowerRunsOnNext::NothingYet {
                a_link_brought_a_newer_tick: true
            },
            "held up once, at tick {newest}"
        );
        assert_eq!(
            runs_on_next_with(&one_in_three, newest),
            WhatAFollowerRunsOnNext::TheTick(newest),
            "one tick in three, at tick {newest}"
        );
    }
}

#[test]
fn the_live_links_join_to_the_ticks_every_one_brought_and_the_newest_any_did() {
    assert_eq!(
        beat_ticks_the_live_links_brought(
            [
                a_link_that_brought(&[6, 7, 9]),
                None,
                a_link_that_brought(&[5, 6, 7]),
                a_link_that_brought(&[2]),
            ]
            .map(|brought| brought.map(since_its_first)),
            5
        ),
        Some(BeatTicksTheLiveLinksBrought {
            every_link_keeping_pace_brought: BeatTicksALinkBrought::only(6).with_tick(7),
            newest_any_brought: 9,
        })
    );
    assert_eq!(
        beat_ticks_the_live_links_brought(
            [a_link_that_brought(&[2]).map(since_its_first), None],
            5
        ),
        None
    );
}

/// A link keeps which of the 63 ticks before its newest it brought, whatever
/// order they arrive in, and forgets those further back.
#[test]
fn a_link_keeps_the_ticks_it_brought_back_from_its_newest() {
    assert_eq!(
        a_link_that_brought(&[3, 5, 4]),
        a_link_that_brought(&[3, 4, 5])
    );
    assert_eq!(a_link_that_brought(&[1, 100]), a_link_that_brought(&[100]));
}

/// A node that last ran on the newest tick its links brought, or a later one,
/// has no tick of theirs since that run to run on.
///
/// Mental-revert: without the check a run on a later tick than every link's
/// newest finds that newest tick again, one the node already ran past.
#[test]
fn no_tick_is_brought_since_a_run_on_the_newest_or_a_later_one() {
    let brought = BeatTicksALinkBrought::only(4).with_tick(5).with_tick(6);
    assert_eq!(brought.newest_brought_since_the_last_run(0), None);
    assert_eq!(brought.newest_brought_since_the_last_run(-2), None);
    assert_eq!(brought.newest_brought_since_the_last_run(1), Some(6));
    assert_eq!(brought.newest_brought_since_the_last_run(i64::MAX), Some(6));
}

#[test]
fn only_a_run_or_a_drain_is_a_run() {
    assert!(
        WhatThisLookFound::RunOnTheTick(
            the_beats_own_tick(3, &a_beat_on_its_timer()),
            a_beat_on_its_timer()
        )
        .is_a_run()
    );
    assert!(
        WhatThisLookFound::DrainOnTheTick(
            crate::core::context::ProjectBeatTick {
                index: 3,
                pace_ns: 3 * PERIOD_NS
            },
            a_beat_on_its_timer()
        )
        .is_a_run()
    );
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
    let driven = a_beat_on_its_timer().anchored_on_a_device_frame(
        crate::core::context::FramesOfABeatSource::CapturedByADevice,
        anchor,
    );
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

/// A host that records the tick of each run.
#[derive(Default)]
pub(crate) struct ItsHost {
    pub(crate) ticks_run: Vec<crate::core::execution::continuous_schedule::TickOfARun>,
    pub(crate) input_mailboxes: Option<std::sync::Arc<crate::iceoryx2::InputMailboxesInner>>,
    pub(crate) beat_inbound_link_ids: Option<std::sync::Arc<[String]>>,
}

impl NodeSchedulingLoopHost for ItsHost {
    fn process(&mut self, _counted_on_the_step_ledger: bool) {
        self.ticks_run.push(
            crate::core::execution::continuous_schedule::tick_of_the_run_in_progress()
                .expect("a run on a tick"),
        );
    }

    fn note_step_finished(&mut self, _step_index: u64) {}

    fn input_mailboxes(&self) -> Option<std::sync::Arc<crate::iceoryx2::InputMailboxesInner>> {
        self.input_mailboxes.clone()
    }

    fn beat_inbound_link_ids(&self) -> Option<std::sync::Arc<[String]>> {
        self.beat_inbound_link_ids.clone()
    }

    fn output_writer(&self) -> Option<std::sync::Arc<crate::iceoryx2::OutputWriterInner>> {
        None
    }

    fn control_arrival_fd(&self) -> Option<RawWaitedDescriptor> {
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
}

/// The follower chose the camera's tick 11 on the beat as its frames drove it: the run is timed
/// by the frame's capture that beat carried, whatever drives the beat by the time it runs, as
/// the run reads no clock of its own.
///
/// Fail-without-fix: time the run by the beat as the run starts, and once the timer took the
/// beat over, tick 11 is placed on the timer's grid, a time the frame never had.
#[test]
fn a_followers_run_on_a_frames_tick_is_timed_by_the_beat_it_was_chosen_on() {
    let the_frames_capture_ns = 11 * PERIOD_NS + 3_000_000;
    let chosen = a_beat_driven_by_device_frames(11, the_frames_capture_ns);
    let mut host = ItsHost::default();
    let mut runs = ReactiveRunsOnTheBeat::default();

    runs.run(
        Some(WhatThisLookFound::RunOnTheTick(
            the_beats_own_tick(11, &chosen),
            chosen,
        )),
        &mut host,
    );

    let ticks_run = &host.ticks_run;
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
    let mut host = ItsHost::default();
    let mut runs = ReactiveRunsOnTheBeat::default();

    runs.run(
        Some(WhatThisLookFound::RunOnTheTick(
            the_beats_own_tick(10, &driven),
            driven,
        )),
        &mut host,
    );
    runs.run(
        Some(WhatThisLookFound::DrainOnTheTick(
            runs.last_run_on_the_beat.expect("it ran on tick 10"),
            driven,
        )),
        &mut host,
    );
    runs.run(
        Some(WhatThisLookFound::RunOnTheTick(
            the_beats_own_tick(11, &driven),
            driven,
        )),
        &mut host,
    );

    let dts: Vec<i64> = host.ticks_run.iter().map(|tick| tick.dt_ns).collect();
    let period_ns = driven.beat.period_ns_rounded();
    assert_eq!(dts, vec![period_ns, 0, period_ns]);
}

/// The follower runs on the camera's tick 10, the camera falls silent and the timer takes the beat
/// over, and the follower runs again on tick 10 to take what an in-order port still holds: the
/// run again keeps the frame's capture as its time and spans no time.
///
/// Fail-without-fix: time the run again by the beat as it is driven now, and tick 10 is placed on
/// the timer's grid, so a tick that already ran moves in time.
#[test]
fn a_followers_run_again_on_a_frames_tick_keeps_its_time_once_the_timer_drives_the_beat() {
    let the_frames_capture_ns = 10 * PERIOD_NS + 3_000_000;
    let on_the_cameras_frames = a_beat_driven_by_device_frames(10, the_frames_capture_ns);
    let on_its_timer = on_the_cameras_frames
        .handed_to_its_timer_after_its_source_fell_silent(None, 15 * PERIOD_NS)
        .expect("device frames drive the beat");
    let mut host = ItsHost::default();
    let mut runs = ReactiveRunsOnTheBeat::default();

    runs.run(
        Some(WhatThisLookFound::RunOnTheTick(
            the_beats_own_tick(10, &on_the_cameras_frames),
            on_the_cameras_frames,
        )),
        &mut host,
    );
    runs.run(
        Some(WhatThisLookFound::DrainOnTheTick(
            runs.last_run_on_the_beat.expect("it ran on tick 10"),
            on_its_timer,
        )),
        &mut host,
    );

    let run_again = host.ticks_run[1];
    assert_eq!(run_again.index, 10);
    assert_eq!(run_again.pace_ns, the_frames_capture_ns);
    assert_eq!(run_again.dt_ns, 0);
}

/// The follower runs on the timer's tick 10, the camera's frames then drive the beat, and it next
/// runs on the camera's tick 13: that run's `dt` spans the three ticks since its run before, as
/// its two skipped ticks say.
///
/// Fail-without-fix: count the camera's ticks afresh as what drives the beat changes, and the run
/// on tick 13 spans one period, the time of the two ticks skipped lost.
#[test]
fn a_followers_dt_spans_the_ticks_since_its_run_before_as_the_beat_changes_hands() {
    let on_its_timer = a_beat_on_its_timer();
    let on_the_cameras_frames = a_beat_driven_by_device_frames(13, 13 * PERIOD_NS);
    let mut host = ItsHost::default();
    let mut runs = ReactiveRunsOnTheBeat::default();

    runs.run(
        Some(WhatThisLookFound::RunOnTheTick(
            the_beats_own_tick(10, &on_its_timer),
            on_its_timer,
        )),
        &mut host,
    );
    runs.run(
        Some(WhatThisLookFound::RunOnTheTick(
            the_beats_own_tick(13, &on_the_cameras_frames),
            on_the_cameras_frames,
        )),
        &mut host,
    );

    let run_on_the_cameras_tick = host.ticks_run[1];
    assert_eq!(run_on_the_cameras_tick.ticks_skipped, 2);
    assert_eq!(
        run_on_the_cameras_tick.dt_ns,
        3 * on_the_cameras_frames.beat.period_ns_rounded()
    );
}

/// Tick `index` at the time the beat, as `driven` drives it, has for it.
fn the_beats_own_tick(index: i64, driven: &ProjectBeatAsItIsDriven) -> ProjectBeatTick {
    ProjectBeatTick {
        index,
        pace_ns: driven.pace_ns_of_tick(index),
    }
}

/// A link's ticks keep the time each was first brought with, for as many of the newest as a
/// follower may still run on.
#[test]
fn a_links_ticks_keep_the_time_each_was_brought_with() {
    let mut times = TimesOfTheTicksALinkBrought::default();
    for index in 0..=i64::from(u64::BITS) {
        times.note(BeatTickAMessageWasWrittenOn {
            index,
            pace_ns: index * 17,
        });
    }
    times.note(BeatTickAMessageWasWrittenOn {
        index: 5,
        pace_ns: 1,
    });

    assert_eq!(times.time_ns_of(0), None, "past what a follower may run on");
    assert_eq!(times.time_ns_of(5), Some(85));
    assert_eq!(times.time_ns_of(64), Some(64 * 17));
    assert_eq!(times.time_ns_of(65), None);
}

/// A follower reads a camera's frame before the engine publishes the frame's tick, the camera's
/// frames coming unevenly: its run on that tick has the time the frame was captured at, the time
/// every node running on the tick once it is published has.
///
/// Fail-without-fix: time the run by the beat as it stands, and it gets one period past the
/// newest frame published, 7 ms from the time the frame was captured at.
#[test]
fn a_followers_run_on_a_frame_not_yet_published_has_the_frames_capture_time() {
    use crate::core::context::{ProjectClock, ProjectClockSpec};
    use crate::core::execution::continuous_schedule::beat_tick_a_message_written_now_carries;
    use crate::iceoryx2::channel_sample_test_support::{
        TestChannelSample, TestLinkIntoAnInputPort,
    };
    use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeatSource;

    let project_clock = ProjectClock::starting_now(ProjectClockSpec::Real {
        beat: ProjectBeat::DEFAULT,
        beat_source: Some(ProjectBeatSource::Node("camera".to_string())),
    });
    project_clock.note_the_node_its_beat_source_resolves_to(Some("camera-node-run"));
    let mailboxes = std::sync::Arc::new(crate::iceoryx2::InputMailboxesInner::new());
    mailboxes.add_port("beat", 16, crate::iceoryx2::ReadMode::SkipToLatest);
    let link = TestLinkIntoAnInputPort::bound_into(&mailboxes, "beat", 16);
    let host = ItsHost {
        input_mailboxes: Some(mailboxes),
        beat_inbound_link_ids: Some(std::sync::Arc::from(["L-test-beat".to_string()])),
        ..Default::default()
    };
    // A real clock's pace time is the machine's time.
    let write_the_frame = |sequence: u64, captured_at_ns: i64| {
        project_clock
            .write_on_a_device_frame("camera-node-run", sequence, captured_at_ns, || {
                let tick = beat_tick_a_message_written_now_carries();
                link.send_written_on_the_timed_beat_tick(
                    &TestChannelSample::carrying(0, &[0; 4]),
                    tick,
                );
                tick.ok_or("the frame is written on no tick")
            })
            .expect("the frame is written on a tick of the beat")
    };

    let first_captured_at_ns = project_clock.pace_now_ns();
    write_the_frame(0, first_captured_at_ns);
    let mut reports = Vec::new();
    project_clock.take_the_device_frame_reports_waiting_up_to(Duration::ZERO, &mut reports);
    for report in reports {
        project_clock.publish_the_tick_of_a_device_frame(report);
    }
    let captured_at_ns = first_captured_at_ns + PERIOD_NS + 7_000_000;
    let tick_of_the_frame = write_the_frame(1, captured_at_ns);
    assert_eq!(tick_of_the_frame.pace_ns, captured_at_ns);

    let found = ReactiveRunsOnTheBeat::default().look(&host, &project_clock);
    let Some(WhatThisLookFound::RunOnTheTick(tick, driven)) = found else {
        panic!("the follower runs on the frame's tick: {found:?}");
    };
    assert_ne!(
        driven.pace_ns_of_tick(tick.index),
        captured_at_ns,
        "the beat does not have the frame's time yet"
    );
    assert_eq!(
        (tick.index, tick.pace_ns),
        (tick_of_the_frame.index, captured_at_ns)
    );
}
