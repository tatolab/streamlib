// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A `newest` read by a reactive node following the project's beat takes no
//! message written on a later tick than its run's; any other run's takes the
//! newest.

use super::*;
use crate::core::execution::continuous_schedule::{
    TicksOfANodesRuns, WhatTheTickCounts, run_on_a_tick,
};
use crate::core::execution::reactive_runs_on_the_beat::{
    BeatTicksALinkBrought, BeatTicksTheLiveLinksBrought,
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
        mailboxes.beat_ticks_the_live_links_brought_among(&["L-declared".to_string()], 0),
        Some(BeatTicksTheLiveLinksBrought {
            every_link_keeping_pace_brought: BeatTicksALinkBrought::only(4)
                .with_tick(5)
                .with_tick(6),
            newest_any_brought: 6,
        }),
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

fn has_data_in_a_run_counting(
    mailboxes: &InputMailboxesInner,
    counts: WhatTheTickCounts,
    tick: i64,
) -> bool {
    let run =
        TicksOfANodesRuns::counting(counts, PERIOD_NS).of_a_run_due(tick, tick * PERIOD_NS, 0);
    run_on_a_tick(run, || mailboxes.has_data("in"))
}

/// A `newest` port holding only a message of a later tick than the run's has nothing for the
/// run; one holding a message of its tick has, and the later one waits for the run on its tick.
///
/// Fail-without-fix: judge readiness by queue depth alone, and the run on tick 5 is told a
/// message waits that its read then does not return.
#[test]
fn a_newest_port_holding_only_a_later_ticks_message_has_nothing_for_a_capped_run() {
    let (mailboxes, output_writer) =
        a_port_read_as_fed_by_a_native_writer("follower/readiness", ReadMode::SkipToLatest);
    written_on_the_beat_tick(&output_writer, 6);
    let follows = WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs;

    assert!(!has_data_in_a_run_counting(&mailboxes, follows, 5));
    assert_eq!(read_newest_in_a_run_counting(&mailboxes, follows, 5), None);

    written_on_the_beat_tick(&output_writer, 5);
    assert!(has_data_in_a_run_counting(&mailboxes, follows, 5));
    assert_eq!(
        read_newest_in_a_run_counting(&mailboxes, follows, 5).as_deref(),
        Some("tick 5")
    );
    assert!(has_data_in_a_run_counting(&mailboxes, follows, 6));
    assert_eq!(
        read_newest_in_a_run_counting(&mailboxes, follows, 6).as_deref(),
        Some("tick 6"),
        "the later tick's message waits for the run on it"
    );
}

/// A run on the timer of a beat whose clock names a source reads no message of a later tick,
/// so a run still in progress as the source's first frame is written leaves that frame for the
/// run on its tick; a run on a timer no source drives still takes the newest.
///
/// Fail-without-fix: leave a run on the timer uncapped whatever its clock names, and it takes
/// the frame of the tick the source's frames drive next, which that tick's run then never reads.
#[test]
fn a_run_on_the_timer_of_a_beat_naming_a_source_leaves_a_later_ticks_frame() {
    let (mailboxes, output_writer) =
        a_port_read_as_fed_by_a_native_writer("timer/naming-a-source", ReadMode::SkipToLatest);
    for tick in [4, 5, 6] {
        written_on_the_beat_tick(&output_writer, tick);
    }

    assert_eq!(
        read_newest_in_a_run_counting(
            &mailboxes,
            WhatTheTickCounts::TheProjectsBeatOnItsTimerReadUpToTheTick,
            5
        )
        .as_deref(),
        Some("tick 5")
    );
    assert_eq!(
        read_newest_in_a_run_counting(
            &mailboxes,
            WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames,
            6
        )
        .as_deref(),
        Some("tick 6")
    );
}

/// An in-order port read in a run capped at its tick still hands each message in the order it
/// arrived, whatever tick wrote it.
#[test]
fn an_in_order_port_read_in_a_capped_run_takes_each_message_in_order() {
    let (mailboxes, output_writer) =
        a_port_read_as_fed_by_a_native_writer("timer/in-order", ReadMode::ReadNextInOrder);
    for tick in [6, 7] {
        written_on_the_beat_tick(&output_writer, tick);
    }
    let capped = WhatTheTickCounts::TheProjectsBeatOnItsTimerReadUpToTheTick;

    assert!(has_data_in_a_run_counting(&mailboxes, capped, 5));
    assert_eq!(
        read_newest_in_a_run_counting(&mailboxes, capped, 5).as_deref(),
        Some("tick 6")
    );
    assert_eq!(
        read_newest_in_a_run_counting(&mailboxes, capped, 5).as_deref(),
        Some("tick 7")
    );
}
