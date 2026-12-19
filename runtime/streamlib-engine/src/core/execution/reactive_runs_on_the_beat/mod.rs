// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a reactive node that follows the project's beat runs. While its
//! project runs free of the step barrier, such a node runs once for each tick
//! every live one of its beat inbound links has brought, as that tick: it sees
//! the tick on `ctx.tick`, reads on each port the newest message of that tick
//! or an earlier one, and what it writes carries the tick. A node fed by
//! several nodes on the beat so makes one run for each tick, never one for
//! each input.
//!
//! Behind the step barrier every continuous node runs once each step, and a
//! reactive node fed by one follows the steps: it waits for each step's wave to
//! reach its depth, runs once on what reached it if anything did, as the
//! step's tick, and notes the step finished. It never waits on an arrival, so
//! an upstream that wrote nothing in a step holds nothing. Within a step it
//! runs again on the step's tick only while a port still holds one of the
//! ordered messages counted as the step began, and never more times than the
//! most one port held. A message that arrives later, as one from a node paced
//! by real time may at any moment, is read by one of those runs or waits for
//! the next step, so no such node holds a step open.
//!
//! A tick no link ever brings holds nothing: a link whose newest tick is more
//! than [`TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR`] behind the beat is
//! not waited on, and once no link is live the node runs whenever an input
//! arrives, as any reactive node does. Ticks passed over are skipped and
//! counted, never caught up. A run that advances the tick is the only one per
//! tick. While no newer tick is due, the node runs again on the tick it last
//! ran on as long as an in-order port still holds a message; a message still
//! queued once a newer tick is due is taken by that tick's run, or a run again
//! on it, never lost.

use std::time::{Duration, Instant};

use super::continuous_schedule::{
    HowDtIsCounted, TicksOfANodesRuns, WhatTheTickCounts, run_on_a_tick,
};
use super::node_scheduling_loop::{
    CONTINUOUS_LOOP_CLOCK_RECHECK, ClockANodeSchedulingLoopPacesOn, NodeSchedulingLoopControl,
    NodeSchedulingLoopHost, drain_input_listener, send_each_kept_message_to_a_reader_it_missed,
};
use crate::core::context::{
    BeatTickPublishedAfter, DrivenBy, ProjectBeat, ProjectBeatAsItIsDriven,
    ticks_passed_over_between,
};

#[cfg(test)]
mod tests;

/// How many ticks of the beat a node waits on a beat inbound link that has
/// brought nothing newer before it runs without it: long enough for an
/// upstream run that went past its tick to deliver, short enough that an
/// upstream that stopped writing delays one run only briefly.
pub(crate) const TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR: i64 = 4;

/// The oldest and the newest of the newest ticks the live beat inbound links
/// of a node brought: the tick every live link has brought, and the newest any
/// has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NewestBeatTicksOfTheLiveLinks {
    pub(crate) every_live_link_brought: i64,
    pub(crate) newest_any_brought: i64,
}

/// The oldest live tick of the beat at `current_beat_tick`: a link whose
/// newest tick is older is silent, and waited on no longer.
pub(crate) fn the_oldest_live_beat_tick(current_beat_tick: i64) -> i64 {
    current_beat_tick.saturating_sub(TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR)
}

/// Fold the newest tick each beat inbound link brought (`None` for one that
/// brought none yet) into [`NewestBeatTicksOfTheLiveLinks`] over the links whose
/// newest tick is `oldest_live_tick` or later; `None` when no link is live.
pub(crate) fn newest_beat_ticks_of_the_live_links(
    newest_beat_tick_of_each_link: impl IntoIterator<Item = Option<i64>>,
    oldest_live_tick: i64,
) -> Option<NewestBeatTicksOfTheLiveLinks> {
    newest_beat_tick_of_each_link
        .into_iter()
        .flatten()
        .filter(|newest| *newest >= oldest_live_tick)
        .fold(None, |folded, newest| {
            Some(match folded {
                None => NewestBeatTicksOfTheLiveLinks {
                    every_live_link_brought: newest,
                    newest_any_brought: newest,
                },
                Some(NewestBeatTicksOfTheLiveLinks {
                    every_live_link_brought,
                    newest_any_brought,
                }) => NewestBeatTicksOfTheLiveLinks {
                    every_live_link_brought: every_live_link_brought.min(newest),
                    newest_any_brought: newest_any_brought.max(newest),
                },
            })
        })
}

/// What a node that follows the beat runs next, judged from the newest tick
/// its live beat inbound links brought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhatAFollowerRunsOnNext {
    /// Every live beat inbound link brought this tick or a later one, and the
    /// node has not run on it or a later one yet.
    TheTick(i64),
    /// A live beat inbound link has not brought the tick the node would run on
    /// next; `a_link_brought_a_newer_tick` while another brought one, so the
    /// node looks again once that link may have fallen silent.
    NothingYet { a_link_brought_a_newer_tick: bool },
    /// No beat inbound link is live, so the node runs whenever an input arrives.
    WhateverArrives,
}

/// What a node that last ran on `last_tick_run` runs next, its live beat
/// inbound links having brought `live` (`None` when none is live).
pub(crate) fn what_a_follower_runs_on_next(
    live: Option<NewestBeatTicksOfTheLiveLinks>,
    last_tick_run: Option<i64>,
) -> WhatAFollowerRunsOnNext {
    let Some(NewestBeatTicksOfTheLiveLinks {
        every_live_link_brought,
        newest_any_brought,
    }) = live
    else {
        return WhatAFollowerRunsOnNext::WhateverArrives;
    };
    let not_run_yet = |tick: i64| last_tick_run.is_none_or(|last| tick > last);
    if not_run_yet(every_live_link_brought) {
        WhatAFollowerRunsOnNext::TheTick(every_live_link_brought)
    } else {
        WhatAFollowerRunsOnNext::NothingYet {
            a_link_brought_a_newer_tick: not_run_yet(newest_any_brought),
        }
    }
}

/// What one look at a reactive node's inputs and clock found it should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhatThisLookFound {
    /// Its clock runs behind the step barrier and it follows the steps.
    FollowTheSteps,
    /// Run on this tick of the beat, the next its inputs all brought, timed
    /// by the beat as it was driven when the tick was chosen.
    RunOnTheTick(i64, ProjectBeatAsItIsDriven),
    /// Run again on this tick, the one it last ran on, to take what an
    /// in-order port still holds, timed by the beat as it was driven then.
    DrainOnTheTick(i64, ProjectBeatAsItIsDriven),
    /// Run on what arrived, on no tick.
    RunOnWhatArrived,
    /// Wait, for no longer than a tick: a live beat inbound link is behind
    /// another, and may be falling silent.
    WaitOnALinkBehind,
    /// Wait, for no longer than a tick: an input is queued that the node takes
    /// once a live beat inbound link brings a newer tick, or once every one has
    /// fallen silent, which no arrival announces.
    WaitWithAnInputQueued,
    /// Wait for an input.
    Wait,
}

impl WhatThisLookFound {
    /// Whether it found a run due.
    pub(crate) fn is_a_run(self) -> bool {
        matches!(
            self,
            Self::RunOnTheTick(..) | Self::DrainOnTheTick(..) | Self::RunOnWhatArrived
        )
    }
}

/// The runs of one reactive node: on the beat while it follows it, in each
/// step while it follows the steps, and on each arrival otherwise.
#[derive(Debug, Default)]
pub(crate) struct ReactiveRunsOnTheBeat {
    /// The tick the node last ran on, while it followed the beat.
    last_tick_run: Option<i64>,
    /// The beat its ticks were last counted on, whether device frames drove
    /// it, and their times.
    ticks_of_its_runs: Option<((ProjectBeat, HowDtIsCounted), TicksOfANodesRuns)>,
    /// Ticks skipped between two of its runs on the beat, so far.
    ticks_skipped: u64,
    /// The last step it handled while it followed the steps.
    last_step_handled: Option<u64>,
}

impl ReactiveRunsOnTheBeat {
    /// Whether the node follows the steps now: `clock` runs behind the step
    /// barrier, and the node was told inbound links from nodes that run in
    /// each step.
    fn follows_the_steps(
        host: &impl NodeSchedulingLoopHost,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) -> bool {
        clock.runs_behind_the_step_barrier()
            && host
                .beat_inbound_link_ids()
                .is_some_and(|beat_inbound_link_ids| !beat_inbound_link_ids.is_empty())
    }

    /// Look at the node's inputs and `clock` for what it should do now; `None`
    /// for a node with no input mailboxes.
    pub(crate) fn look(
        &self,
        host: &impl NodeSchedulingLoopHost,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) -> Option<WhatThisLookFound> {
        let beat_inbound_link_ids = host
            .beat_inbound_link_ids()
            .filter(|beat_inbound_link_ids| !beat_inbound_link_ids.is_empty());
        if beat_inbound_link_ids.is_some() && clock.runs_behind_the_step_barrier() {
            return Some(WhatThisLookFound::FollowTheSteps);
        }
        let mailboxes = host.input_mailboxes()?;
        let run_on_what_arrived_or_wait = || {
            if mailboxes.any_port_has_data() {
                WhatThisLookFound::RunOnWhatArrived
            } else {
                WhatThisLookFound::Wait
            }
        };
        let Some(beat_inbound_link_ids) = beat_inbound_link_ids else {
            return Some(run_on_what_arrived_or_wait());
        };
        let driven = clock.beat_as_it_is_driven();
        let current_beat_tick = driven.current_tick_index(clock.pace_now_ns());
        let live = mailboxes.newest_beat_ticks_of_the_live_links_among(
            &beat_inbound_link_ids,
            the_oldest_live_beat_tick(current_beat_tick),
        );
        Some(
            match what_a_follower_runs_on_next(live, self.last_tick_run) {
                WhatAFollowerRunsOnNext::TheTick(tick) => {
                    WhatThisLookFound::RunOnTheTick(tick, driven)
                }
                WhatAFollowerRunsOnNext::NothingYet {
                    a_link_brought_a_newer_tick,
                } => match self.last_tick_run {
                    Some(last_tick_run) if mailboxes.an_in_order_port_holds_a_message() => {
                        WhatThisLookFound::DrainOnTheTick(last_tick_run, driven)
                    }
                    _ if a_link_brought_a_newer_tick => WhatThisLookFound::WaitOnALinkBehind,
                    _ if mailboxes.any_port_has_data() => WhatThisLookFound::WaitWithAnInputQueued,
                    _ => WhatThisLookFound::Wait,
                },
                WhatAFollowerRunsOnNext::WhateverArrives => run_on_what_arrived_or_wait(),
            },
        )
    }

    /// The longest the node waits for an input after `found` before it looks
    /// again: one tick while it waits on a link behind another, or with an
    /// input queued, so it runs without a link that fell silent once the beat
    /// leaves that link behind; `longest_otherwise` otherwise.
    pub(crate) fn longest_wait(
        found: Option<WhatThisLookFound>,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
        longest_otherwise: Duration,
    ) -> Duration {
        if !matches!(
            found,
            Some(WhatThisLookFound::WaitOnALinkBehind | WhatThisLookFound::WaitWithAnInputQueued)
        ) {
            return longest_otherwise;
        }
        let beat_period_ns = u64::try_from(clock.beat().period_ns_rounded()).unwrap_or(0);
        Duration::from_nanos(beat_period_ns).min(longest_otherwise)
    }

    /// Run the run `found` names: on its tick, the ticks between it and the
    /// node's run before counted skipped, or on what arrived. `found` that is
    /// no run, or `None` for a node with no input mailboxes, runs on what
    /// arrived. A run on a tick is timed by the beat as it was driven when the
    /// tick was chosen, once the engine published the tick while device
    /// frames drove it then.
    pub(crate) fn run(
        &mut self,
        found: Option<WhatThisLookFound>,
        host: &mut impl NodeSchedulingLoopHost,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) {
        let (tick_index, ticks_skipped, driven_as_it_was_chosen) = match found {
            Some(WhatThisLookFound::RunOnTheTick(tick_index, driven)) => {
                let ticks_skipped = self.last_tick_run.map_or(0, |last_tick_run| {
                    ticks_passed_over_between(last_tick_run, tick_index)
                });
                (tick_index, ticks_skipped, driven)
            }
            Some(WhatThisLookFound::DrainOnTheTick(tick_index, driven)) => (tick_index, 0, driven),
            _ => {
                host.process(true);
                return;
            }
        };
        if ticks_skipped > 0 {
            self.ticks_skipped = self.ticks_skipped.saturating_add(ticks_skipped);
            tracing::debug!(
                "a reactive node on the project's beat passed over {ticks_skipped} tick(s) its \
                 inputs never all brought, which are skipped, not caught up ({} skipped so far)",
                self.ticks_skipped
            );
        }
        let driven =
            the_beat_a_run_on_a_tick_is_timed_by(tick_index, driven_as_it_was_chosen, host, clock);
        let counted_on = (
            driven.beat,
            HowDtIsCounted::on_the_beat_as_it_is_driven(&driven),
        );
        let ticks = match &mut self.ticks_of_its_runs {
            Some((counted_before, ticks)) if *counted_before == counted_on => ticks,
            ticks_of_its_runs => {
                &mut ticks_of_its_runs
                    .insert((
                        counted_on,
                        TicksOfANodesRuns::on_the_beat_as_it_is_driven(
                            WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs,
                            &driven,
                        ),
                    ))
                    .1
            }
        };
        let tick = ticks.of_a_run_due(
            tick_index,
            driven.pace_ns_of_tick(tick_index),
            ticks_skipped,
        );
        run_on_a_tick(tick, || host.process(true));
        self.last_tick_run = Some(tick_index);
    }

    /// Run the node once in each step, in its wave, for as long as it follows
    /// the steps; `Stop` once a control stopped it.
    pub(crate) fn run_the_steps_while_it_follows_them(
        &mut self,
        host: &mut impl NodeSchedulingLoopHost,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) -> NodeSchedulingLoopControl {
        let mut ticks = TicksOfANodesRuns::counting(
            WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs,
            clock.beat().period_ns_rounded(),
        );
        host.note_whether_it_follows_the_steps(true);
        let left_with = 'following: loop {
            if host.take_arrived_control() == NodeSchedulingLoopControl::Stop {
                break NodeSchedulingLoopControl::Stop;
            }
            send_each_kept_message_to_a_reader_it_missed(host);
            if !Self::follows_the_steps(host, clock) {
                break NodeSchedulingLoopControl::KeepRunning;
            }
            let Some(step_index) = host.wait_for_a_step_opened_after(
                self.last_step_handled,
                CONTINUOUS_LOOP_CLOCK_RECHECK,
            ) else {
                continue;
            };
            drain_input_listener(host);
            if let Some(mailboxes) = host
                .input_mailboxes()
                .filter(|mailboxes| mailboxes.any_port_has_data())
            {
                let queued_as_the_step_began = mailboxes.ordered_messages_queued_now();
                let step_tick = i64::try_from(step_index).unwrap_or(i64::MAX);
                let tick = ticks.of_a_run_due(step_tick, clock.pace_now_ns(), 0);
                run_on_a_tick(tick, || host.process(true));
                // The node runs again only while a port still holds a message counted as the
                // step began, and no more times than the most one port held. A node outside the
                // barrier, paced by real time, may keep writing: a later message is read by one
                // of these runs or waits for the next step, and none holds the step open.
                for _ in 1..queued_as_the_step_began.most_on_one_port() {
                    if !mailboxes.an_in_order_port_holds_a_message_of(&queued_as_the_step_began) {
                        break;
                    }
                    if host.take_arrived_control() == NodeSchedulingLoopControl::Stop {
                        break 'following NodeSchedulingLoopControl::Stop;
                    }
                    run_on_a_tick(tick, || host.process(true));
                }
            }
            host.note_step_finished(step_index);
            self.last_step_handled = Some(step_index);
        };
        host.note_whether_it_follows_the_steps(false);
        left_with
    }
}

/// The beat a run on tick `tick_index`, chosen while the beat was driven as
/// `driven_as_it_was_chosen`, is timed by. While device frames drove it then
/// and no tick as new was published yet, the frame of the tick is written
/// before the engine publishes the tick, so the run waits for the publish, for
/// no longer than [`TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR`] ticks, and
/// is timed by the beat that carries the tick's time. Otherwise, and once the
/// timer drives the beat in its place, the beat as it was chosen, so a tick
/// already chosen keeps its frame's time.
fn the_beat_a_run_on_a_tick_is_timed_by(
    tick_index: i64,
    driven_as_it_was_chosen: ProjectBeatAsItIsDriven,
    host: &mut impl NodeSchedulingLoopHost,
    clock: &impl ClockANodeSchedulingLoopPacesOn,
) -> ProjectBeatAsItIsDriven {
    let published_up_to_the_tick = |driven: &ProjectBeatAsItIsDriven| match driven.driven_by {
        DrivenBy::DeviceFrames { newest, .. } => Some(newest.index >= tick_index),
        DrivenBy::ItsTimer { .. } => None,
    };
    if published_up_to_the_tick(&driven_as_it_was_chosen) != Some(false) {
        return driven_as_it_was_chosen;
    }
    let period_ns = u64::try_from(driven_as_it_was_chosen.beat.period_ns_rounded()).unwrap_or(0);
    let longest_wait = Duration::from_nanos(period_ns)
        .saturating_mul(TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR as u32);
    let waiting_since = Instant::now();
    loop {
        let driven_now = clock.beat_as_it_is_driven();
        match published_up_to_the_tick(&driven_now) {
            Some(true) => return driven_now,
            None => return driven_as_it_was_chosen,
            Some(false) => {}
        }
        let wait_left = longest_wait.saturating_sub(waiting_since.elapsed());
        if wait_left.is_zero() {
            return driven_as_it_was_chosen;
        }
        if host.wait_for_a_beat_tick_published_after(
            Some(tick_index.saturating_sub(1)),
            wait_left.min(CONTINUOUS_LOOP_CLOCK_RECHECK),
        ) == BeatTickPublishedAfter::DeviceFramesNoLongerDriveTheBeat
        {
            return driven_as_it_was_chosen;
        }
    }
}
