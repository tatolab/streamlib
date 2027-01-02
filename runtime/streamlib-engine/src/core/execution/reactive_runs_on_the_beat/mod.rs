// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a reactive node that follows the project's beat runs. While its
//! project runs free of the step barrier, such a node runs once for each tick
//! every live one of its beat inbound links that keeps pace has brought, as
//! that tick: it sees the tick on `ctx.tick`, reads on each port the newest
//! message of that tick or an earlier one, and what it writes carries the tick.
//! A node fed by several nodes on the beat so makes one run for each tick,
//! never one for each input.
//!
//! A link keeps pace while it brings nearly every tick the node's other links
//! bring, however late. One that brings fewer, as a 30 fps source beside a
//! 60 fps one, never holds the node to its own rate: the node reads its newest
//! message again until the next one arrives. Links none of which keeps pace, as
//! two that take turns, run the node on each tick any of them brings.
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
//! not waited on, unless it brought the tick the node last ran on and another
//! went ahead of it less than that long ago: a frame that took many ticks to
//! make reaches the links one after another, every one of them far behind the
//! beat. And once no link is live the node runs whenever an input
//! arrives, as any reactive node does. Ticks passed over are skipped and
//! counted, never caught up. A run that advances the tick is the only one per
//! tick. While no newer tick is due, the node runs again on the tick it last
//! ran on as long as an in-order port still holds a message; a message still
//! queued once a newer tick is due is taken by that tick's run, or a run again
//! on it, never lost.

use std::collections::VecDeque;
use std::time::Duration;

use streamlib_ipc_types::BeatTickAMessageWasWrittenOn;

use super::continuous_schedule::{
    HowDtIsCounted, TicksOfANodesRuns, WhatTheTickCounts, run_on_a_tick,
};
use super::node_scheduling_loop::{
    CONTINUOUS_LOOP_CLOCK_RECHECK, ClockANodeSchedulingLoopPacesOn, NodeSchedulingLoopControl,
    NodeSchedulingLoopHost, drain_input_listener, send_each_kept_message_to_a_reader_it_missed,
    tick_of_the_beat_a_step_fell_in,
};
use crate::core::context::{
    ProjectBeat, ProjectBeatAsItIsDriven, ProjectBeatTick, ticks_passed_over_between,
};

#[cfg(test)]
pub(crate) mod tests;

/// How many ticks of the beat a node waits on a beat inbound link that has
/// brought nothing newer before it runs without it: long enough for an
/// upstream run that went past its tick to deliver, short enough that an
/// upstream that stopped writing delays one run only briefly.
pub(crate) const TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR: i64 = 4;

/// How many runs in a row a node makes on what its last run left undrawn, no
/// input arriving: about a second of a 60 Hz beat, past any write the GPU
/// finishes, so a picture that never can be drawn does not run it for good.
pub(crate) const RUNS_AGAIN_WITHOUT_AN_INPUT: u32 = 64;

/// How many of the latest ticks tell whether a link brings nearly every one.
const TICKS_A_LINK_IS_JUDGED_BY: i64 = 8;

/// The most of the 64 latest ticks a link that keeps pace with the others passes over: a frame
/// or two dropped now and then, and fewer than a 56 fps source beside a 60 fps one.
const MOST_TICKS_PASSED_OVER_KEEPING_PACE: i64 = 3;

/// How many ticks a link newer than that is judged by for each it may pass over, one at least.
const TICKS_JUDGED_BY_FOR_EACH_PASSED_OVER: i64 = 16;

/// The ticks [`BeatTicksALinkBrought`] tells apart: one for each of its bits.
const TICKS_A_LINKS_BITS_REACH_BACK: usize = u64::BITS as usize;

/// The ticks of the beat one inbound link, or every one of several, brought:
/// the newest, and which of the 63 before it were brought too. A link brings
/// its ticks in order, so one it passed over is one its upstream skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BeatTicksALinkBrought {
    newest: i64,
    /// Bit `k` set when tick `newest - k` was brought.
    brought_back_from_the_newest: u64,
}

impl BeatTicksALinkBrought {
    /// Tick `tick` alone.
    pub(crate) fn only(tick: i64) -> Self {
        Self {
            newest: tick,
            brought_back_from_the_newest: 1,
        }
    }

    /// The ticks `brought_so_far`, none when `None`, and `tick`.
    pub(crate) fn brought_so_far_and_tick(brought_so_far: Option<Self>, tick: i64) -> Self {
        brought_so_far.map_or(Self::only(tick), |brought| brought.with_tick(tick))
    }

    /// These ticks counted back from `tick`: bit `k` set for tick `tick - k`.
    fn counted_back_from(self, tick: i64) -> u64 {
        if tick >= self.newest {
            shifted_left(
                self.brought_back_from_the_newest,
                tick.saturating_sub(self.newest),
            )
        } else {
            shifted_right(
                self.brought_back_from_the_newest,
                self.newest.saturating_sub(tick),
            )
        }
    }

    /// These ticks and `tick`.
    pub(crate) fn with_tick(self, tick: i64) -> Self {
        if tick > self.newest {
            return Self {
                newest: tick,
                brought_back_from_the_newest: shifted_left(
                    self.brought_back_from_the_newest,
                    tick.saturating_sub(self.newest),
                ) | 1,
            };
        }
        Self {
            brought_back_from_the_newest: self.brought_back_from_the_newest
                | shifted_left(1, self.newest.saturating_sub(tick)),
            ..self
        }
    }

    /// The ticks both these and `other` brought, up to the older of their
    /// newest ticks, which both reached.
    fn brought_by_both(self, other: Self) -> Self {
        let reached = self.newest.min(other.newest);
        let back_from_the_tick_reached = |brought: Self| {
            shifted_right(
                brought.brought_back_from_the_newest,
                brought.newest.saturating_sub(reached),
            )
        };
        Self {
            newest: reached,
            brought_back_from_the_newest: back_from_the_tick_reached(self)
                & back_from_the_tick_reached(other),
        }
    }

    /// The ticks either these or `other` brought.
    fn brought_by_either(self, other: Self) -> Self {
        let (ahead, behind) = if self.newest >= other.newest {
            (self, other)
        } else {
            (other, self)
        };
        Self {
            brought_back_from_the_newest: ahead.brought_back_from_the_newest
                | shifted_left(
                    behind.brought_back_from_the_newest,
                    ahead.newest.saturating_sub(behind.newest),
                ),
            ..ahead
        }
    }

    /// Whether a link that first brought `first_brought` is about to bring tick `tick`: it has not
    /// reached it, and of the [`TICKS_A_LINK_IS_JUDGED_BY`] ticks before it, or those since its
    /// first, it passed over one at most. A link that brings every other tick, or stopped, is not.
    pub(crate) fn is_about_to_bring(self, tick: i64, first_brought: i64) -> bool {
        if self.newest >= tick {
            return false;
        }
        let ticks_judged_by = tick
            .saturating_sub(first_brought)
            .clamp(1, TICKS_A_LINK_IS_JUDGED_BY);
        let brought_back_from_the_tick_before = shifted_left(
            self.brought_back_from_the_newest,
            tick.saturating_sub(1).saturating_sub(self.newest),
        );
        let brought = brought_back_from_the_tick_before & !shifted_left(u64::MAX, ticks_judged_by);
        ticks_judged_by - i64::from(brought.count_ones()) <= 1 && brought != 0
    }

    /// The newest of these ticks among the `ticks_since_the_last_run` newest,
    /// those later than the tick the node last ran on, if any; `None` when
    /// that run was on the newest of these ticks or a later one.
    fn newest_brought_since_the_last_run(self, ticks_since_the_last_run: i64) -> Option<i64> {
        if ticks_since_the_last_run <= 0 {
            return None;
        }
        let brought_after_the_last_run =
            self.brought_back_from_the_newest & !shifted_left(u64::MAX, ticks_since_the_last_run);
        (brought_after_the_last_run != 0).then(|| {
            self.newest
                .saturating_sub(i64::from(brought_after_the_last_run.trailing_zeros()))
        })
    }
}

/// The ticks of the beat one inbound link brought that a node may still run on, each with the
/// time its message carried: as many of the newest as [`BeatTicksALinkBrought`] reaches back.
#[derive(Debug, Default)]
pub(crate) struct TimesOfTheTicksALinkBrought {
    newest_last: VecDeque<BeatTickAMessageWasWrittenOn>,
}

impl TimesOfTheTicksALinkBrought {
    /// Note that the link brought `tick`; one it brought before keeps the time it first had.
    pub(crate) fn note(&mut self, tick: BeatTickAMessageWasWrittenOn) {
        if self.time_ns_of(tick.index).is_some() {
            return;
        }
        if self.newest_last.len() == TICKS_A_LINKS_BITS_REACH_BACK {
            self.newest_last.pop_front();
        }
        self.newest_last.push_back(tick);
    }

    /// The oldest tick still noted: the first the link brought, until more came after it than
    /// are noted.
    pub(crate) fn oldest(&self) -> Option<i64> {
        self.newest_last.front().map(|brought| brought.index)
    }

    /// The pace time the message that brought tick `tick` carried, in nanoseconds.
    pub(crate) fn time_ns_of(&self, tick: i64) -> Option<i64> {
        self.newest_last
            .iter()
            .rev()
            .find(|brought| brought.index == tick)
            .map(|brought| brought.pace_ns)
    }
}

/// `bits` moved `by` places toward the high end, none left past 64.
fn shifted_left(bits: u64, by: i64) -> u64 {
    u32::try_from(by)
        .ok()
        .and_then(|by| bits.checked_shl(by))
        .unwrap_or(0)
}

/// `bits` moved `by` places toward the low end, none left past 64.
fn shifted_right(bits: u64, by: i64) -> u64 {
    u32::try_from(by)
        .ok()
        .and_then(|by| bits.checked_shr(by))
        .unwrap_or(0)
}

/// Whether the ticks set in `bits` follow one another, none between them left out.
fn are_in_a_row(bits: u64) -> bool {
    let from_the_lowest = bits.checked_shr(bits.trailing_zeros()).unwrap_or(0);
    from_the_lowest & from_the_lowest.wrapping_add(1) == 0
}

/// What the live beat inbound links of a node brought: the ticks every one that
/// keeps pace brought, up to the oldest of their newest ticks, or those any
/// brought when none keeps pace, and the newest any brought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BeatTicksTheLiveLinksBrought {
    pub(crate) every_link_keeping_pace_brought: BeatTicksALinkBrought,
    pub(crate) newest_any_brought: i64,
}

/// The oldest live tick of the beat at `current_beat_tick`: a link whose
/// newest tick is older is silent, and waited on no longer.
pub(crate) fn the_oldest_live_beat_tick(current_beat_tick: i64) -> i64 {
    current_beat_tick.saturating_sub(TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR)
}

/// The ticks one inbound link brought, and the oldest it is known to have brought, before which
/// it is not judged.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BeatTicksALinkBroughtSinceItsFirst {
    pub(crate) brought: BeatTicksALinkBrought,
    pub(crate) first_brought: i64,
}

impl BeatTicksALinkBroughtSinceItsFirst {
    /// Whether the link keeps pace with `links`, itself among them: of the ticks up to its
    /// newest that another brought, back to its first or as far as a link's are told apart, it
    /// passed over no more than [`MOST_TICKS_PASSED_OVER_KEEPING_PACE`], or only ticks in a row, no
    /// more than a silent link is waited for: an upstream held up once, as one is while its project
    /// starts, and not a slower one, which passes ticks over again and again.
    fn keeps_pace_with(self, links: &[Self]) -> bool {
        let newest = self.brought.newest;
        let ticks_judged_by = newest.saturating_sub(self.first_brought).saturating_add(1);
        let any_brought = links.iter().fold(0, |any_brought, link| {
            any_brought | link.brought.counted_back_from(newest)
        });
        let passed_over = any_brought
            & !self.brought.counted_back_from(newest)
            & !shifted_left(u64::MAX, ticks_judged_by);
        let may_pass_over = (ticks_judged_by / TICKS_JUDGED_BY_FOR_EACH_PASSED_OVER)
            .clamp(1, MOST_TICKS_PASSED_OVER_KEEPING_PACE);
        let ticks_passed_over = i64::from(passed_over.count_ones());
        ticks_passed_over <= may_pass_over
            || ticks_passed_over <= TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR
                && are_in_a_row(passed_over)
    }
}

/// Join the ticks each beat inbound link brought (`None` for one that brought
/// none yet) into [`BeatTicksTheLiveLinksBrought`] over the links whose newest
/// tick is `oldest_live_tick` or later; `None` when no link is live.
pub(crate) fn beat_ticks_the_live_links_brought(
    beat_ticks_each_link_brought: impl IntoIterator<Item = Option<BeatTicksALinkBroughtSinceItsFirst>>,
    oldest_live_tick: i64,
) -> Option<BeatTicksTheLiveLinksBrought> {
    let live: Vec<_> = beat_ticks_each_link_brought
        .into_iter()
        .flatten()
        .filter(|link| link.brought.newest >= oldest_live_tick)
        .collect();
    let any_link_brought = live
        .iter()
        .map(|link| link.brought)
        .reduce(BeatTicksALinkBrought::brought_by_either)?;
    Some(BeatTicksTheLiveLinksBrought {
        every_link_keeping_pace_brought: live
            .iter()
            .filter(|link| link.keeps_pace_with(&live))
            .map(|link| link.brought)
            .reduce(BeatTicksALinkBrought::brought_by_both)
            .unwrap_or(any_link_brought),
        newest_any_brought: any_link_brought.newest,
    })
}

/// What a node that follows the beat runs next, judged from the ticks its
/// live beat inbound links brought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhatAFollowerRunsOnNext {
    /// Every live beat inbound link that keeps pace brought this tick, and the node has not
    /// run on it or a later one yet; once the links have shared no tick for
    /// longer than a silent link is waited on, the newest tick every one of them
    /// reached, which not every link brought.
    TheTick(i64),
    /// A live beat inbound link has not brought the tick the node would run on
    /// next; `a_link_brought_a_newer_tick` while another brought one, so the
    /// node looks again once that link may have fallen silent.
    NothingYet { a_link_brought_a_newer_tick: bool },
    /// No beat inbound link is live, so the node runs whenever an input arrives.
    WhateverArrives,
}

/// What a node that last ran on `last_tick_run` runs next, its live beat
/// inbound links having brought `live` (`None` when none is live): the newest
/// tick since that run every live link that keeps pace brought. A tick one of them passed over is
/// one its upstream skipped, so the node skips it too and waits for the links
/// behind. Once its links have shared no tick since its last run for longer
/// than a silent link is waited on, or on its first run on the beat, it runs on
/// the newest tick every one reached.
pub(crate) fn what_a_follower_runs_on_next(
    live: Option<BeatTicksTheLiveLinksBrought>,
    last_tick_run: Option<i64>,
) -> WhatAFollowerRunsOnNext {
    let Some(BeatTicksTheLiveLinksBrought {
        every_link_keeping_pace_brought,
        newest_any_brought,
    }) = live
    else {
        return WhatAFollowerRunsOnNext::WhateverArrives;
    };
    let every_link_keeping_pace_reached = every_link_keeping_pace_brought.newest;
    let ticks_since_the_last_run = last_tick_run.map_or(i64::MAX, |last| {
        every_link_keeping_pace_reached.saturating_sub(last)
    });
    if ticks_since_the_last_run <= 0 {
        return WhatAFollowerRunsOnNext::NothingYet {
            a_link_brought_a_newer_tick: last_tick_run.is_none_or(|last| newest_any_brought > last),
        };
    }
    match every_link_keeping_pace_brought
        .newest_brought_since_the_last_run(ticks_since_the_last_run)
    {
        Some(tick) => WhatAFollowerRunsOnNext::TheTick(tick),
        None if ticks_since_the_last_run > TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR => {
            WhatAFollowerRunsOnNext::TheTick(every_link_keeping_pace_reached)
        }
        None => WhatAFollowerRunsOnNext::NothingYet {
            a_link_brought_a_newer_tick: true,
        },
    }
}

/// What one look at a reactive node's inputs and clock found it should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhatThisLookFound {
    /// Its clock runs behind the step barrier and it follows the steps.
    FollowTheSteps,
    /// Run on this tick of the beat, the next its inputs all brought, at the
    /// time the messages of the tick carried, counted on the beat as it was
    /// driven when the tick was chosen.
    RunOnTheTick(ProjectBeatTick, ProjectBeatAsItIsDriven),
    /// Run again on this tick, the one it last ran on, at the time that run
    /// had, to take what an in-order port still holds; its runs counted on the
    /// beat as it is driven now.
    DrainOnTheTick(ProjectBeatTick, ProjectBeatAsItIsDriven),
    /// Run on what arrived, on no tick.
    RunOnWhatArrived,
    /// Wait, for no longer than a tick: a live beat inbound link is behind
    /// another, and may be falling silent.
    WaitOnALinkBehind,
    /// Wait, for no longer than a tick: an input is queued, or its last run
    /// left something to draw, that the node takes once a live beat inbound
    /// link brings a newer tick, or once every one has fallen silent, which no
    /// arrival announces.
    WaitWithAnInputQueued,
    /// Wait for an input, for no longer than a tick, then run without one: the
    /// node's last run left something it can draw once the GPU got further.
    RunAgainUnlessAnInputArrives,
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
    /// The tick of the beat the node last ran on while it followed the beat, and
    /// its time, or the one its last run in a step fell in, at the step's time.
    last_run_on_the_beat: Option<ProjectBeatTick>,
    /// The beat its ticks were last counted on, whether device frames drove
    /// it, and their times.
    ticks_of_its_runs: Option<((ProjectBeat, HowDtIsCounted), TicksOfANodesRuns)>,
    /// Ticks skipped between two of its runs on the beat, so far.
    ticks_skipped: u64,
    /// The last step it handled while it followed the steps.
    last_step_handled: Option<u64>,
    /// Its latest runs in a row that no input called for.
    runs_again_without_an_input: u32,
    /// The tick of its last run, and the beat's tick as the node first saw that
    /// a link had brought a newer one.
    a_link_went_ahead_of_the_run: Option<(i64, i64)>,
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
        &mut self,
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
        let has_something_left_to_draw = self.runs_again_without_an_input
            < RUNS_AGAIN_WITHOUT_AN_INPUT
            && host.its_last_run_left_something_to_draw();
        let run_on_what_arrived_or_wait = || {
            if mailboxes.any_port_has_data() {
                WhatThisLookFound::RunOnWhatArrived
            } else if has_something_left_to_draw {
                WhatThisLookFound::RunAgainUnlessAnInputArrives
            } else {
                WhatThisLookFound::Wait
            }
        };
        let Some(beat_inbound_link_ids) = beat_inbound_link_ids else {
            return Some(run_on_what_arrived_or_wait());
        };
        let driven = clock.beat_as_it_is_driven();
        let current_beat_tick = driven.current_tick_index(clock.pace_now_ns());
        let live = self.what_the_links_waited_for_brought(current_beat_tick, |oldest_live_tick| {
            mailboxes
                .beat_ticks_the_live_links_brought_among(&beat_inbound_link_ids, oldest_live_tick)
        });
        Some(
            match what_a_follower_runs_on_next(
                live,
                self.last_run_on_the_beat.map(|last| last.index),
            ) {
                WhatAFollowerRunsOnNext::TheTick(index) => {
                    // A camera's frame is read before the engine publishes its tick, whose time
                    // the beat only estimates until then; the frame carries its capture's.
                    let pace_ns = mailboxes
                        .time_ns_a_beat_tick_was_brought_with(&beat_inbound_link_ids, index)
                        .unwrap_or_else(|| driven.pace_ns_of_tick(index));
                    WhatThisLookFound::RunOnTheTick(ProjectBeatTick { index, pace_ns }, driven)
                }
                WhatAFollowerRunsOnNext::NothingYet {
                    a_link_brought_a_newer_tick,
                } => match self.last_run_on_the_beat {
                    Some(last_run) if mailboxes.an_in_order_port_holds_a_message() => {
                        WhatThisLookFound::DrainOnTheTick(last_run, driven)
                    }
                    _ if a_link_brought_a_newer_tick => WhatThisLookFound::WaitOnALinkBehind,
                    // A newer tick runs it, or its links fall silent.
                    _ if mailboxes.any_port_has_data() || has_something_left_to_draw => {
                        WhatThisLookFound::WaitWithAnInputQueued
                    }
                    _ => WhatThisLookFound::Wait,
                },
                WhatAFollowerRunsOnNext::WhateverArrives => run_on_what_arrived_or_wait(),
            },
        )
    }

    /// What the links the node waits for brought, `brought_since` answering it for those whose
    /// newest tick is the one it is given or later. Those are the links live on the beat at
    /// `current_beat_tick`, and, until [`TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR`] after a
    /// newer tick than that of the node's last run reached it, every one that brought that run's.
    fn what_the_links_waited_for_brought(
        &mut self,
        current_beat_tick: i64,
        brought_since: impl Fn(i64) -> Option<BeatTicksTheLiveLinksBrought>,
    ) -> Option<BeatTicksTheLiveLinksBrought> {
        let oldest_live_tick = the_oldest_live_beat_tick(current_beat_tick);
        let Some(last_run) = self.last_run_on_the_beat.map(|last| last.index) else {
            return brought_since(oldest_live_tick);
        };
        let went_ahead = brought_since(last_run.min(oldest_live_tick))
            .filter(|brought| brought.newest_any_brought > last_run);
        let seen_on = match self.a_link_went_ahead_of_the_run {
            Some((of_the_run, seen_on)) if of_the_run == last_run => seen_on,
            _ => current_beat_tick,
        };
        self.a_link_went_ahead_of_the_run = went_ahead.map(|_| (last_run, seen_on));
        went_ahead
            .filter(|_| {
                current_beat_tick.saturating_sub(seen_on)
                    < TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR
            })
            .or_else(|| brought_since(oldest_live_tick))
    }

    /// The longest the node waits for an input after `found` before it looks
    /// again: one tick while it waits on a link behind another, or with an
    /// input queued, so it runs without a link that fell silent once the beat
    /// leaves that link behind, or before it runs again on what its last run
    /// left; `longest_otherwise` otherwise.
    pub(crate) fn longest_wait(
        found: Option<WhatThisLookFound>,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
        longest_otherwise: Duration,
    ) -> Duration {
        if !matches!(
            found,
            Some(
                WhatThisLookFound::WaitOnALinkBehind
                    | WhatThisLookFound::WaitWithAnInputQueued
                    | WhatThisLookFound::RunAgainUnlessAnInputArrives
            )
        ) {
            return longest_otherwise;
        }
        let beat_period_ns = u64::try_from(clock.beat().period_ns_rounded()).unwrap_or(0);
        Duration::from_nanos(beat_period_ns).min(longest_otherwise)
    }

    /// Run the run `found` names: on its tick, the ticks between it and the
    /// node's run before counted skipped, on what arrived, or on what its last
    /// run left. `found` that is no run, or `None` for a node with no input
    /// mailboxes, runs on what arrived. A run on a tick has the time the tick was chosen with, so a
    /// tick chosen on a device frame keeps its frame's time once the timer
    /// drives the beat; a run again on a tick has the time it ran on it.
    /// Its `dt` and skipped ticks count from its run before, whatever drove
    /// the beat then.
    pub(crate) fn run(
        &mut self,
        found: Option<WhatThisLookFound>,
        host: &mut impl NodeSchedulingLoopHost,
    ) {
        self.runs_again_without_an_input =
            if found == Some(WhatThisLookFound::RunAgainUnlessAnInputArrives) {
                self.runs_again_without_an_input.saturating_add(1)
            } else {
                0
            };
        let (tick_index, pace_ns, ticks_skipped, driven) = match found {
            Some(WhatThisLookFound::RunOnTheTick(tick, driven)) => {
                let ticks_skipped = self.last_run_on_the_beat.map_or(0, |last_run| {
                    ticks_passed_over_between(last_run.index, tick.index)
                });
                (tick.index, tick.pace_ns, ticks_skipped, driven)
            }
            Some(WhatThisLookFound::DrainOnTheTick(last_run, driven)) => {
                (last_run.index, last_run.pace_ns, 0, driven)
            }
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
                        )
                        .after_a_run_on(self.last_run_on_the_beat),
                    ))
                    .1
            }
        };
        let tick = ticks.of_a_run_due(tick_index, pace_ns, ticks_skipped);
        run_on_a_tick(tick, || host.process(true));
        self.last_run_on_the_beat = Some(ProjectBeatTick {
            index: tick_index,
            pace_ns,
        });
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
        )
        .after_a_run_on(self.last_run_on_the_beat);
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
                let step_ns = clock.pace_now_ns();
                let tick = ticks.of_a_run_due(step_tick, step_ns, 0);
                run_on_a_tick(tick, || host.process(true));
                // Its next run on the beat counts on from this one.
                self.last_run_on_the_beat = Some(tick_of_the_beat_a_step_fell_in(clock, step_ns));
                self.ticks_of_its_runs = None;
                self.runs_again_without_an_input = 0;
                // The node runs again only while a port still holds a message counted as the
                // step began, and no more times than the most one port held. A node outside the
                // barrier, paced by real time, may keep writing: a later message is read by one
                // of these runs or waits for the next step, and none holds the step open.
                for _ in 1..queued_as_the_step_began.most_on_one_port() {
                    if !mailboxes.an_in_order_port_holds_a_message_of(&queued_as_the_step_began) {
                        break;
                    }
                    if host.take_arrived_control_with_a_run_owed()
                        == NodeSchedulingLoopControl::Stop
                    {
                        break 'following NodeSchedulingLoopControl::Stop;
                    }
                    run_on_a_tick(tick, || host.process(true));
                }
            }
            host.note_step_finished(step_index);
            self.last_step_handled = Some(step_index);
        };
        if let Some(mailboxes) = host.input_mailboxes() {
            mailboxes.forget_the_beat_ticks_the_links_brought();
        }
        host.note_whether_it_follows_the_steps(false);
        left_with
    }
}
