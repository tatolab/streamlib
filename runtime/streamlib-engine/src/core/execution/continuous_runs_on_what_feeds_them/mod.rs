// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A continuous node on its project's beat, fed by nodes that write on each tick too: other
//! continuous nodes, the reactive nodes following them, and function nodes in helpers of their
//! own. Free of the step barrier they all start as the tick falls, so before it runs the node
//! waits for what they write on that tick, and its `newest` reads take nothing written on a later
//! one. A position a node moves on each tick is then the one of the frame it draws: read as it
//! happens to arrive, some frames would repeat the last position and the next go twice as far.
//!
//! The wait never costs the node a tick: it is no longer than the time the node's last run left
//! before the next tick, and a link that keeps bringing its ticks later than that is not waited on
//! for a while.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::continuous_schedule::{TickOfARun, WhatTheTickCounts, run_on_a_tick};
use super::node_scheduling_loop::NodeSchedulingLoopHost;

/// The part of a tick of the beat a run waits at most for what feeds it: far longer than a node
/// that keeps up takes, and short enough that a stalled one never costs the node its tick.
const PART_OF_A_TICK_WAITED_AT_MOST: u32 = 2;

/// The longest a run waits for what feeds it however long a tick of the beat is, since the node
/// takes no command to stop meanwhile.
const LONGEST_WAIT: Duration = Duration::from_millis(250);

/// How long one look at the links is from the next.
const BETWEEN_TWO_LOOKS_AT_THE_LINKS: Duration = Duration::from_micros(100);

/// How many runs in a row wait in vain on a link before it is not waited on for a while.
const WAITS_IN_VAIN_IN_A_ROW: u32 = 3;

/// How many ticks a link that kept bringing its ticks too late is not waited on, about a second
/// of a 60 Hz beat.
const TICKS_A_LATE_LINK_IS_NOT_WAITED_ON: i64 = 64;

/// How a link was waited on in vain lately.
#[derive(Debug, Default)]
struct WaitsInVainOnALink {
    in_a_row: u32,
    /// The first tick it is waited on again.
    waited_on_again_from: Option<i64>,
}

/// The runs of one continuous node on the beat, each once what feeds it brought the run's tick.
#[derive(Debug, Default)]
pub(crate) struct RunsOnWhatFeedsThem {
    last_run_took: Duration,
    waits_in_vain_by_link_id: HashMap<String, WaitsInVainOnALink>,
}

impl RunsOnWhatFeedsThem {
    /// Run `host`'s node on `tick`, on a beat of ticks `beat_period` apart, once every link it was
    /// told it waits on brought the tick, or once waiting longer could cost it a tick.
    pub(crate) fn run_once_its_links_brought(
        &mut self,
        host: &mut impl NodeSchedulingLoopHost,
        tick: TickOfARun,
        beat_period: Duration,
    ) {
        let tick = self.tick_once_its_links_brought_it(host, tick, beat_period);
        let running_since = Instant::now();
        run_on_a_tick(tick, || host.process(false));
        self.last_run_took = running_since.elapsed();
    }

    /// `tick` once every link `host` was told its node waits on brought it, or after the longest
    /// this run waits; the run's `newest` reads then take no message of a later tick. A link that
    /// does not bring nearly every tick is not waited on, and a node told no link runs at once.
    fn tick_once_its_links_brought_it(
        &mut self,
        host: &impl NodeSchedulingLoopHost,
        tick: TickOfARun,
        beat_period: Duration,
    ) -> TickOfARun {
        let Some(link_ids) = host
            .beat_inbound_link_ids()
            .filter(|link_ids| !link_ids.is_empty())
        else {
            return tick;
        };
        let Some(mailboxes) = host.input_mailboxes() else {
            return tick;
        };
        let waited_on = link_ids
            .iter()
            .filter(|link_id| self.is_waited_on_at(link_id, tick.index));
        let mut yet_to_bring_it = mailboxes.links_about_to_bring_a_beat_tick(waited_on, tick.index);
        if !yet_to_bring_it.is_empty() {
            let longest_wait = self.longest_wait(beat_period);
            let waiting_since = Instant::now();
            while !yet_to_bring_it.is_empty() && waiting_since.elapsed() < longest_wait {
                std::thread::sleep(BETWEEN_TWO_LOOKS_AT_THE_LINKS);
                yet_to_bring_it = mailboxes
                    .links_about_to_bring_a_beat_tick(yet_to_bring_it.into_iter(), tick.index);
            }
        }
        self.note_the_waits_in_vain(&link_ids, &yet_to_bring_it, tick.index);
        TickOfARun {
            counts: match tick.counts {
                WhatTheTickCounts::TheProjectsBeat => {
                    WhatTheTickCounts::TheProjectsBeatOnItsTimerReadUpToTheTick
                }
                counts => counts,
            },
            ..tick
        }
    }

    /// The longest a run waits: part of a tick, and no longer than a run as long as the last one
    /// would leave before the next tick falls.
    fn longest_wait(&self, beat_period: Duration) -> Duration {
        let period_ns = beat_period.as_nanos().max(1);
        let left_before_the_next_tick_ns = period_ns - self.last_run_took.as_nanos() % period_ns;
        let left_before_the_next_tick =
            Duration::from_nanos(u64::try_from(left_before_the_next_tick_ns).unwrap_or(u64::MAX));
        (beat_period / PART_OF_A_TICK_WAITED_AT_MOST)
            .min(left_before_the_next_tick)
            .min(LONGEST_WAIT)
    }

    fn is_waited_on_at(&self, link_id: &str, tick: i64) -> bool {
        self.waits_in_vain_by_link_id
            .get(link_id)
            .and_then(|waits| waits.waited_on_again_from)
            .is_none_or(|again_from| tick >= again_from)
    }

    /// Note that the run on `tick` waited in vain on each link of `never_brought_it`, among the
    /// links `link_ids` the node waits on.
    fn note_the_waits_in_vain(
        &mut self,
        link_ids: &[String],
        never_brought_it: &[&String],
        tick: i64,
    ) {
        self.waits_in_vain_by_link_id.retain(|link_id, waits| {
            link_ids.contains(link_id)
                && (never_brought_it.contains(&link_id)
                    || waits.waited_on_again_from.is_some_and(|from| tick < from))
        });
        for &link_id in never_brought_it {
            let waits = self
                .waits_in_vain_by_link_id
                .entry(link_id.clone())
                .or_default();
            waits.in_a_row += 1;
            if waits.in_a_row >= WAITS_IN_VAIN_IN_A_ROW {
                *waits = WaitsInVainOnALink {
                    in_a_row: 0,
                    waited_on_again_from: Some(
                        tick.saturating_add(TICKS_A_LATE_LINK_IS_NOT_WAITED_ON),
                    ),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests;
