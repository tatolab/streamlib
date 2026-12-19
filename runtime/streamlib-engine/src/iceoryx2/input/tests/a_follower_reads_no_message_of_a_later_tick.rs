// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A `newest` read by a reactive node following the project's beat takes no
//! message written on a later tick than its run's; any other run's takes the
//! newest.

use super::*;
use crate::core::execution::continuous_schedule::{
    TicksOfANodesRuns, WhatTheTickCounts, run_on_a_tick,
};

const PERIOD_NS: i64 = 50_000_000;

fn written_on_the_beat_tick(output_writer: &crate::iceoryx2::OutputWriterInner, tick: i64) {
    let on_the_beat = TicksOfANodesRuns::on_the_projects_beat_with_a_period_of(PERIOD_NS)
        .of_a_run_due(tick, tick * PERIOD_NS, 0);
    run_on_a_tick(on_the_beat, || {
        write_starting_a_group(output_writer, &format!("tick {tick}"));
    });
}

fn read_newest_in_a_run_counting(
    mailboxes: &InputMailboxesInner,
    counts: WhatTheTickCounts,
    tick: i64,
) -> Option<String> {
    let run =
        TicksOfANodesRuns::counting(counts, PERIOD_NS).of_a_run_due(tick, tick * PERIOD_NS, 0);
    run_on_a_tick(run, || {
        mailboxes
            .read_raw("in")
            .unwrap()
            .map(|message| String::from_utf8(message.payload.to_vec()).unwrap())
    })
}

/// Fail-without-fix: read with `pop_latest` at the read, and the run on tick 5
/// takes tick 6's message, a frame its upstream wrote a tick ahead of it.
#[test]
fn a_followers_run_on_a_tick_reads_no_message_written_on_a_later_one() {
    let (mailboxes, output_writer) =
        a_port_read_as_fed_by_a_native_writer("follower/capped", ReadMode::SkipToLatest);
    for tick in [4, 5, 6] {
        written_on_the_beat_tick(&output_writer, tick);
    }

    assert_eq!(
        mailboxes.newest_beat_ticks_of_the_live_links_among(&["L-declared".to_string()], 0),
        Some(
            crate::core::execution::reactive_runs_on_the_beat::NewestBeatTicksOfTheLiveLinks {
                every_live_link_brought: 6,
                newest_any_brought: 6,
            }
        ),
        "a tick counts once its message arrives, before any read takes it"
    );
    assert_eq!(
        read_newest_in_a_run_counting(
            &mailboxes,
            WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs,
            5
        )
        .as_deref(),
        Some("tick 5")
    );
    assert_eq!(
        read_newest_in_a_run_counting(
            &mailboxes,
            WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs,
            6
        )
        .as_deref(),
        Some("tick 6"),
        "the message of the later tick waits for the run on it"
    );
}

/// A continuous node on the beat reads the newest message on a `newest`
/// port, whatever tick it was written on: only a follower's reads are capped.
#[test]
fn a_continuous_runs_newest_read_takes_the_newest_message() {
    let (mailboxes, output_writer) =
        a_port_read_as_fed_by_a_native_writer("continuous/uncapped", ReadMode::SkipToLatest);
    for tick in [4, 5, 6] {
        written_on_the_beat_tick(&output_writer, tick);
    }

    assert_eq!(
        read_newest_in_a_run_counting(&mailboxes, WhatTheTickCounts::TheProjectsBeat, 5).as_deref(),
        Some("tick 6")
    );
}
