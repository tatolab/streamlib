// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A continuous node on its project's beat, fed by function nodes that run on the same tick in
//! helpers of their own. Free of the step barrier both start as the tick falls, so before it runs
//! the node waits for what they answer for that tick, and its `newest` reads take nothing written
//! on a later one: a value an `Lfo` feeds it is the one of the frame it draws.

use std::time::{Duration, Instant};

use super::continuous_schedule::{TickOfARun, WhatTheTickCounts};
use super::node_scheduling_loop::NodeSchedulingLoopHost;
use super::reactive_runs_on_the_beat::the_oldest_live_beat_tick;

/// The part of a tick of the beat a run waits at most for what its function nodes answer: far
/// longer than one takes, and short enough that a stalled one never costs the node its tick.
const PART_OF_A_TICK_WAITED_AT_MOST: i64 = 2;

/// The longest a run waits for its function nodes however long a tick of the beat is, since the
/// node takes no command to stop meanwhile.
const LONGEST_WAIT: Duration = Duration::from_millis(250);

/// How long one look at the links is from the next.
const BETWEEN_TWO_LOOKS_AT_THE_LINKS: Duration = Duration::from_micros(100);

/// `tick`, a run's on a beat of ticks `beat_period_ns` apart, once every live one of the links
/// `host` was told its node waits on brought it, or a part of a tick later, at most [`LONGEST_WAIT`]; the run's `newest`
/// reads then take no message of a later tick. A link that brought nothing for a few ticks is
/// not waited on, and a node told no link runs at once.
pub(crate) fn tick_once_the_links_waited_on_brought_it(
    host: &impl NodeSchedulingLoopHost,
    tick: TickOfARun,
    beat_period_ns: i64,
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
    let longest_wait = Duration::from_nanos(
        u64::try_from(beat_period_ns / PART_OF_A_TICK_WAITED_AT_MOST).unwrap_or(0),
    )
    .min(LONGEST_WAIT);
    let waiting_since = Instant::now();
    while mailboxes
        .beat_ticks_the_live_links_brought_among(&link_ids, the_oldest_live_beat_tick(tick.index))
        .is_some_and(|brought| !brought.every_live_link_reached(tick.index))
        && waiting_since.elapsed() < longest_wait
    {
        std::thread::sleep(BETWEEN_TWO_LOOKS_AT_THE_LINKS);
    }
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

#[cfg(test)]
mod tests;
