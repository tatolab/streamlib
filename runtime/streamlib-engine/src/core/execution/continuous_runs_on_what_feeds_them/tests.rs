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
const PERIOD: Duration = Duration::from_nanos(PERIOD_NS as u64);

/// The beat's period in the tests that wait out no tick, far past a test's own time.
const A_LONG_PERIOD: Duration = Duration::from_secs(60);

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
    let (mut host, link) = a_node_waiting_on_an_lfo();
    write_the_answer_for(&link, 9);
    let written = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2));
        write_the_answer_for(&link, 10);
        link
    });

    // A period far past the test's own, so only the answer ends the wait.
    RunsOnWhatFeedsThem::default().run_once_its_links_brought(
        &mut host,
        the_run_on_tick(10),
        A_LONG_PERIOD,
        A_LONG_PERIOD,
    );
    let tick = host.ticks_run[0];

    let mailboxes = host.input_mailboxes.as_ref().expect("its mailboxes");
    assert_eq!(
        mailboxes.time_ns_a_beat_tick_was_brought_with(&["L-test-exposure".to_string()], 10),
        Some(0)
    );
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
    let (mut host, link) = a_node_waiting_on_an_lfo();
    write_the_answer_for(&link, 9);
    let waiting_since = Instant::now();

    RunsOnWhatFeedsThem::default().run_once_its_links_brought(
        &mut host,
        the_run_on_tick(10),
        PERIOD,
        PERIOD,
    );

    let part_of_a_tick = Duration::from_nanos(ProjectBeat::DEFAULT.period_ns_rounded() as u64)
        * QUARTERS_OF_A_TICK_WAITED_AT_MOST
        / 4;
    assert!(waiting_since.elapsed() >= part_of_a_tick - Duration::from_millis(1));
}

/// On a beat of one tick a minute, a stalled LFO still lets the node go on, and be stopped, soon.
///
/// Fail-without-fix: wait half a tick, and this waits 30 seconds.
#[test]
fn a_run_on_a_slow_beat_waits_no_longer_than_the_longest_wait() {
    let (mut host, link) = a_node_waiting_on_an_lfo();
    write_the_answer_for(&link, 9);
    let waiting_since = Instant::now();

    RunsOnWhatFeedsThem::default().run_once_its_links_brought(
        &mut host,
        the_run_on_tick(10),
        A_LONG_PERIOD,
        A_LONG_PERIOD,
    );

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
    let (mut host, link) = a_node_waiting_on_an_lfo();
    let mut runs = RunsOnWhatFeedsThem::default();
    let waiting_since = Instant::now();

    runs.run_once_its_links_brought(&mut host, the_run_on_tick(10), A_LONG_PERIOD, A_LONG_PERIOD);
    write_the_answer_for(&link, 10);
    runs.run_once_its_links_brought(
        &mut host,
        the_run_on_tick(100),
        A_LONG_PERIOD,
        A_LONG_PERIOD,
    );

    assert!(waiting_since.elapsed() < LONGEST_WAIT);
}

/// A node nothing on the beat feeds runs at once, reading as it always did.
#[test]
fn a_run_told_no_link_is_left_as_it_was() {
    let mut host = ItsHost {
        beat_inbound_link_ids: Some(Arc::from([])),
        ..Default::default()
    };
    let tick = the_run_on_tick(10);

    RunsOnWhatFeedsThem::default().run_once_its_links_brought(&mut host, tick, PERIOD, PERIOD);

    assert_eq!(host.ticks_run, [tick]);
}

/// How long the run on `tick` took, its wait included.
fn how_long_a_run_takes(
    runs: &mut RunsOnWhatFeedsThem,
    host: &mut ItsHost,
    tick: i64,
    beat_period: Duration,
) -> Duration {
    let running_since = Instant::now();
    runs.run_once_its_links_brought(host, the_run_on_tick(tick), beat_period, beat_period);
    running_since.elapsed()
}

/// A node that writes on every other tick, as one fed a 30 Hz film does, holds no run on the
/// ticks between.
///
/// Fail-without-fix: wait on every live link, and each of these runs waits the longest wait.
#[test]
fn a_run_waits_on_no_link_that_brings_every_other_tick() {
    let (mut host, link) = a_node_waiting_on_an_lfo();
    for tick in [2, 4, 6, 8, 10] {
        write_the_answer_for(&link, tick);
    }

    let took = how_long_a_run_takes(
        &mut RunsOnWhatFeedsThem::default(),
        &mut host,
        11,
        A_LONG_PERIOD,
    );

    assert!(took < LONGEST_WAIT, "{took:?}");
}

/// One tick passed over does not stop the node waiting on what feeds it.
#[test]
fn a_run_still_waits_on_a_link_that_passed_over_one_tick() {
    let (mut host, link) = a_node_waiting_on_an_lfo();
    for tick in [5, 6, 7, 9] {
        write_the_answer_for(&link, tick);
    }

    let took = how_long_a_run_takes(
        &mut RunsOnWhatFeedsThem::default(),
        &mut host,
        10,
        A_LONG_PERIOD,
    );

    assert!(took >= LONGEST_WAIT, "{took:?}");
}

/// A node that brings every tick, each too late, is waited on for three runs and then not for a
/// while, so it stops taking time from each run.
///
/// Fail-without-fix: keep waiting, and the fourth run waits the longest wait too.
#[test]
fn a_link_always_too_late_is_not_waited_on_for_a_while() {
    let (mut host, link) = a_node_waiting_on_an_lfo();
    let mut runs = RunsOnWhatFeedsThem::default();
    for tick in 10..13 {
        write_the_answer_for(&link, tick - 1);
        let took = how_long_a_run_takes(&mut runs, &mut host, tick, A_LONG_PERIOD);
        assert!(took >= LONGEST_WAIT, "tick {tick}: {took:?}");
    }

    write_the_answer_for(&link, 12);
    let took = how_long_a_run_takes(&mut runs, &mut host, 13, A_LONG_PERIOD);
    assert!(took < LONGEST_WAIT, "{took:?}");

    let waited_on_again = 12 + TICKS_A_LATE_LINK_IS_NOT_WAITED_ON;
    for tick in 13..waited_on_again {
        write_the_answer_for(&link, tick);
    }
    assert!(!runs.is_waited_on_at("L-test-exposure", waited_on_again - 1));
    let took = how_long_a_run_takes(&mut runs, &mut host, waited_on_again, A_LONG_PERIOD);
    assert!(took >= LONGEST_WAIT, "{took:?}");
}

/// A run waits only as long as one like the last leaves before the next tick, counted from when it
/// starts, so waiting never makes a node that kept up skip a tick.
///
/// Fail-without-fix: count from the tick, and a run that starts 10 ms late waits 12 ms more.
#[test]
fn a_run_waits_no_longer_than_one_like_the_last_leaves_before_the_next_tick() {
    let ms = Duration::from_millis;
    let after_a_run_of = |took, until_the_next_tick| {
        RunsOnWhatFeedsThem {
            last_run_took: ms(took),
            ..Default::default()
        }
        .longest_wait(ms(16), ms(until_the_next_tick))
    };

    assert_eq!(after_a_run_of(0, 16), ms(12));
    assert_eq!(after_a_run_of(3, 16), ms(12));
    assert_eq!(after_a_run_of(14, 16), ms(2));
    assert_eq!(after_a_run_of(3, 6), ms(3), "10 ms late");
    assert_eq!(after_a_run_of(16, 16), ms(0));
    assert_eq!(after_a_run_of(20, 16), ms(12), "it ends past the next tick");
    assert_eq!(after_a_run_of(30, 16), ms(2));
}
