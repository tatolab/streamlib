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
//! an upstream that wrote nothing in a step holds nothing.
//!
//! A tick no link ever brings holds nothing: a link whose newest tick is more
//! than [`TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR`] behind the beat is
//! not waited on, and once no link is live the node runs whenever an input
//! arrives, as any reactive node does. Ticks passed over are skipped and
//! counted, never caught up.

use std::time::Duration;

use super::continuous_schedule::{TicksOfANodesRuns, run_on_a_tick};
use super::node_scheduling_loop::{
    CONTINUOUS_LOOP_CLOCK_RECHECK, ClockANodeSchedulingLoopPacesOn, NodeSchedulingLoopControl,
    NodeSchedulingLoopHost, drain_input_listener, send_each_kept_message_to_a_reader_it_missed,
};
use crate::core::context::ProjectBeat;

#[cfg(test)]
mod tests;

/// How many ticks of the beat a node waits on a beat inbound link that has
/// brought nothing newer before it runs without it: long enough for an
/// upstream run that went past its tick to deliver, short enough that an
/// upstream that stopped writing delays one run only briefly.
pub(crate) const TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR: i64 = 4;

/// What a node that follows the beat runs next, judged from the newest tick
/// each of its beat inbound links brought.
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

/// What a node that last ran on `last_tick_run` runs next, its beat inbound
/// links having brought `newest_beat_tick_of_each_link` (`None` for a link
/// that brought none yet) while the beat is at `current_beat_tick`.
pub(crate) fn what_a_follower_runs_on_next(
    newest_beat_tick_of_each_link: impl IntoIterator<Item = Option<i64>>,
    current_beat_tick: i64,
    last_tick_run: Option<i64>,
) -> WhatAFollowerRunsOnNext {
    let oldest_tick_a_live_link_holds =
        current_beat_tick.saturating_sub(TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR);
    let newest_tick_of_each_live_link: Vec<i64> = newest_beat_tick_of_each_link
        .into_iter()
        .flatten()
        .filter(|newest| *newest >= oldest_tick_a_live_link_holds)
        .collect();
    let (Some(every_live_link_brought), Some(newest_any_brought)) = (
        newest_tick_of_each_live_link.iter().min().copied(),
        newest_tick_of_each_live_link.iter().max().copied(),
    ) else {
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

/// The runs of one reactive node: on the beat while it follows it, and on
/// each arrival otherwise.
#[derive(Debug, Default)]
pub(crate) struct ReactiveRunsOnTheBeat {
    /// The tick the node last ran on, while it followed the beat.
    last_tick_run: Option<i64>,
    /// The beat its ticks were last counted on, and their times.
    ticks_of_its_runs: Option<(ProjectBeat, TicksOfANodesRuns)>,
    /// The tick the next pass runs on; `None` for a run off the beat.
    tick_the_next_run_is_on: Option<i64>,
    /// Whether the node waits on a link behind another that brought a newer tick.
    waits_on_a_link_behind: bool,
    /// Ticks skipped between two of its runs on the beat, so far.
    ticks_skipped: u64,
    /// The last step it handled while it followed the steps.
    last_step_handled: Option<u64>,
}

impl ReactiveRunsOnTheBeat {
    /// Whether the node follows the steps now: `clock` runs behind the step
    /// barrier, and the node was told inbound links from nodes that run in
    /// each step.
    pub(crate) fn follows_the_steps(
        &self,
        host: &impl NodeSchedulingLoopHost,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) -> bool {
        clock.runs_behind_the_step_barrier()
            && host
                .beat_inbound_link_ids()
                .is_some_and(|beat_inbound_link_ids| !beat_inbound_link_ids.is_empty())
    }

    /// Run the node once in each step, in its wave, for as long as it
    /// [follows the steps](Self::follows_the_steps); `Stop` once a control
    /// stopped it.
    pub(crate) fn run_the_steps_while_it_follows_them(
        &mut self,
        host: &mut impl NodeSchedulingLoopHost,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) -> NodeSchedulingLoopControl {
        let beat = clock.beat();
        let mut ticks =
            TicksOfANodesRuns::on_the_projects_beat_with_a_period_of(beat.period_ns_rounded());
        host.note_whether_it_follows_the_steps(true);
        let left_with = loop {
            if host.take_arrived_control() == NodeSchedulingLoopControl::Stop {
                break NodeSchedulingLoopControl::Stop;
            }
            send_each_kept_message_to_a_reader_it_missed(host);
            if !self.follows_the_steps(host, clock) {
                break NodeSchedulingLoopControl::KeepRunning;
            }
            let Some(step_index) = host.wait_for_a_step_opened_after(
                self.last_step_handled,
                CONTINUOUS_LOOP_CLOCK_RECHECK,
            ) else {
                continue;
            };
            drain_input_listener(host);
            if host
                .input_mailboxes()
                .is_some_and(|mailboxes| mailboxes.any_port_has_data())
            {
                let step_tick = i64::try_from(step_index).unwrap_or(i64::MAX);
                let tick = ticks.of_a_run_due(step_tick, clock.pace_now_ns(), 0);
                run_on_a_tick(tick, || host.process(true));
            }
            host.note_step_finished(step_index);
            self.last_step_handled = Some(step_index);
        };
        host.note_whether_it_follows_the_steps(false);
        left_with
    }

    /// Whether a run is due now, which [`Self::run_the_run_due`] runs: on the
    /// beat for a node told beat inbound links while `clock` runs free of the
    /// step barrier, and on whatever input arrived otherwise. `None` for a
    /// node with no input mailboxes.
    pub(crate) fn a_run_is_due(
        &mut self,
        host: &impl NodeSchedulingLoopHost,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) -> Option<bool> {
        self.tick_the_next_run_is_on = None;
        self.waits_on_a_link_behind = false;
        let mailboxes = host.input_mailboxes()?;
        let Some(beat_inbound_link_ids) = host
            .beat_inbound_link_ids()
            .filter(|beat_inbound_link_ids| !beat_inbound_link_ids.is_empty())
            .filter(|_| !clock.runs_behind_the_step_barrier())
        else {
            return Some(mailboxes.any_port_has_data());
        };
        let newest_beat_tick_of_each_link = mailboxes.newest_beat_tick_each_inbound_link_brought();
        let current_beat_tick = clock.beat().tick_at(clock.pace_now_ns()).index;
        match what_a_follower_runs_on_next(
            beat_inbound_link_ids
                .iter()
                .filter_map(|link_id| newest_beat_tick_of_each_link.get(link_id).copied()),
            current_beat_tick,
            self.last_tick_run,
        ) {
            WhatAFollowerRunsOnNext::TheTick(tick) => {
                self.tick_the_next_run_is_on = Some(tick);
                Some(true)
            }
            WhatAFollowerRunsOnNext::NothingYet {
                a_link_brought_a_newer_tick,
            } => {
                self.waits_on_a_link_behind = a_link_brought_a_newer_tick;
                Some(false)
            }
            WhatAFollowerRunsOnNext::WhateverArrives => Some(mailboxes.any_port_has_data()),
        }
    }

    /// The longest the node waits for an input before it looks again: one tick
    /// while it waits on a link behind another, so it runs without a link that
    /// fell silent once the beat leaves that link behind; `longest_otherwise`
    /// otherwise.
    pub(crate) fn longest_wait(
        &self,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
        longest_otherwise: Duration,
    ) -> Duration {
        if !self.waits_on_a_link_behind {
            return longest_otherwise;
        }
        let beat_period_ns = u64::try_from(clock.beat().period_ns_rounded()).unwrap_or(0);
        Duration::from_nanos(beat_period_ns).min(longest_otherwise)
    }

    /// Run the run [`Self::a_run_is_due`] found due: as its tick when on the
    /// beat, the ticks between it and the node's run before counted skipped.
    pub(crate) fn run_the_run_due(
        &mut self,
        host: &mut impl NodeSchedulingLoopHost,
        clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) {
        let Some(tick_index) = self.tick_the_next_run_is_on.take() else {
            host.process(true);
            return;
        };
        let beat = clock.beat();
        let ticks = match &mut self.ticks_of_its_runs {
            Some((counted_on, ticks)) if *counted_on == beat => ticks,
            ticks_of_its_runs => {
                &mut ticks_of_its_runs
                    .insert((
                        beat,
                        TicksOfANodesRuns::on_the_projects_beat_with_a_period_of(
                            beat.period_ns_rounded(),
                        ),
                    ))
                    .1
            }
        };
        let ticks_skipped = self.last_tick_run.map_or(0, |last_tick_run| {
            u64::try_from(tick_index.saturating_sub(last_tick_run).saturating_sub(1)).unwrap_or(0)
        });
        if ticks_skipped > 0 {
            self.ticks_skipped = self.ticks_skipped.saturating_add(ticks_skipped);
            tracing::debug!(
                "a reactive node on the project's beat passed over {ticks_skipped} tick(s) its \
                 inputs never all brought, which are skipped, not caught up ({} skipped so far)",
                self.ticks_skipped
            );
        }
        let tick = ticks.of_a_run_due(tick_index, beat.pace_ns_of_tick(tick_index), ticks_skipped);
        run_on_a_tick(tick, || host.process(true));
        self.last_tick_run = Some(tick_index);
    }
}
