// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::*;
use crate::core::context::ProjectBeat;
use crate::core::execution::continuous_schedule::TicksOfANodesRuns;
use crate::core::execution::reactive_runs_on_the_beat::tests::ItsHost;
use crate::iceoryx2::channel_sample_test_support::{TestChannelSample, TestLinkIntoAnInputPort};
use crate::iceoryx2::{InputMailboxesInner, ReadMode};

const PERIOD_NS: i64 = 16_666_667;

/// A node reading an LFO's exposure, told it waits on the LFO's link.
fn a_node_waiting_on_an_lfo() -> (ItsHost, TestLinkIntoAnInputPort) {
    let mailboxes = Arc::new(InputMailboxesInner::new());
    mailboxes.add_port("exposure", 16, ReadMode::SkipToLatest);
    let link = TestLinkIntoAnInputPort::bound_into(&mailboxes, "exposure", 16);
    let host = ItsHost {
        input_mailboxes: Some(mailboxes),
        beat_inbound_link_ids: Some(Arc::from(["L-test-exposure".to_string()])),
        ..Default::default()
    };
    (host, link)
}

fn the_run_on_tick(index: i64) -> TickOfARun {
    TicksOfANodesRuns::on_the_projects_beat_with_a_period_of(PERIOD_NS).of_a_run_due(
        index,
        index * PERIOD_NS,
        0,
    )
}

fn write_the_answer_for(link: &TestLinkIntoAnInputPort, tick: i64) {
    link.send_written_on_the_beat_tick(&TestChannelSample::carrying(0, &[0; 4]), Some(tick));
}

/// Both start as tick 10 falls, and the LFO's value of it comes 2 ms later: the node waits for
/// it, then runs reading nothing past tick 10.
///
/// Fail-without-fix: run at once, and the node draws tick 10 with the LFO's value of tick 9.
#[test]
fn a_run_waits_for_the_answer_of_its_own_tick() {
    let (host, link) = a_node_waiting_on_an_lfo();
    write_the_answer_for(&link, 9);
    let written = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2));
        write_the_answer_for(&link, 10);
        link
    });

    // A period far past the test's own, so only the answer ends the wait.
    let tick = tick_once_the_links_waited_on_brought_it(&host, the_run_on_tick(10), 60_000_000_000);

    let brought = host
        .input_mailboxes
        .as_ref()
        .and_then(|mailboxes| {
            mailboxes.beat_ticks_the_live_links_brought_among(&["L-test-exposure".to_string()], 0)
        })
        .expect("the link brought a tick");
    assert!(brought.every_live_link_reached(10));
    assert_eq!(
        tick.counts,
        WhatTheTickCounts::TheProjectsBeatOnItsTimerReadUpToTheTick
    );
    assert_eq!((tick.index, tick.pace_ns), (10, 10 * PERIOD_NS));
    drop(written.join());
}

/// A stalled LFO that brought tick 9 and not 10 costs a run part of a tick, never the tick.
#[test]
fn a_run_goes_on_without_an_answer_after_part_of_a_tick() {
    let (host, link) = a_node_waiting_on_an_lfo();
    write_the_answer_for(&link, 9);
    let waiting_since = Instant::now();

    tick_once_the_links_waited_on_brought_it(&host, the_run_on_tick(10), PERIOD_NS);

    let part_of_a_tick = Duration::from_nanos(ProjectBeat::DEFAULT.period_ns_rounded() as u64)
        / PART_OF_A_TICK_WAITED_AT_MOST as u32;
    assert!(waiting_since.elapsed() >= part_of_a_tick - Duration::from_millis(1));
}

/// On a beat of one tick a minute, a stalled LFO still lets the node go on, and be stopped, soon.
///
/// Fail-without-fix: wait half a tick, and this waits 30 seconds.
#[test]
fn a_run_on_a_slow_beat_waits_no_longer_than_the_longest_wait() {
    let (host, link) = a_node_waiting_on_an_lfo();
    write_the_answer_for(&link, 9);
    let waiting_since = Instant::now();

    tick_once_the_links_waited_on_brought_it(&host, the_run_on_tick(10), 60_000_000_000);

    let waited = waiting_since.elapsed();
    assert!(waited >= LONGEST_WAIT, "{waited:?}");
    assert!(waited < Duration::from_secs(10), "{waited:?}");
}

/// A link that never brought a tick, or none for longer than a silent one is waited on, holds no
/// run.
///
/// Fail-without-fix: wait on every link told, and each run waits the longest wait.
#[test]
fn a_run_waits_on_no_silent_link() {
    let (host, link) = a_node_waiting_on_an_lfo();
    let a_long_period_ns = 120_000_000_000;
    let waiting_since = Instant::now();

    tick_once_the_links_waited_on_brought_it(&host, the_run_on_tick(10), a_long_period_ns);
    write_the_answer_for(&link, 10);
    tick_once_the_links_waited_on_brought_it(&host, the_run_on_tick(100), a_long_period_ns);

    assert!(waiting_since.elapsed() < LONGEST_WAIT);
}

/// A node no function node feeds runs at once, reading as it always did.
#[test]
fn a_run_told_no_link_is_left_as_it_was() {
    let host = ItsHost {
        beat_inbound_link_ids: Some(Arc::from([])),
        ..Default::default()
    };
    let tick = the_run_on_tick(10);

    assert_eq!(
        tick_once_the_links_waited_on_brought_it(&host, tick, PERIOD_NS),
        tick
    );
}
