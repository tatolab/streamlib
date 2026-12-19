// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const SILENT_AFTER: i64 = TICKS_A_SILENT_BEAT_INBOUND_LINK_IS_WAITED_FOR;

/// What a node runs on next, its links having brought
/// `newest_beat_tick_of_each_link` while the beat is at `current_beat_tick`.
fn runs_on_next(
    newest_beat_tick_of_each_link: impl IntoIterator<Item = Option<i64>>,
    current_beat_tick: i64,
    last_tick_run: Option<i64>,
) -> WhatAFollowerRunsOnNext {
    what_a_follower_runs_on_next(
        newest_beat_ticks_of_the_live_links(
            newest_beat_tick_of_each_link,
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

#[test]
fn the_live_links_fold_to_the_tick_every_one_brought_and_the_newest_any_did() {
    assert_eq!(
        newest_beat_ticks_of_the_live_links([Some(9), None, Some(7), Some(2)], 5),
        Some(NewestBeatTicksOfTheLiveLinks {
            every_live_link_brought: 7,
            newest_any_brought: 9,
        })
    );
    assert_eq!(
        newest_beat_ticks_of_the_live_links([Some(2), None], 5),
        None
    );
}

#[test]
fn only_a_run_or_a_drain_is_a_run() {
    assert!(WhatThisLookFound::RunOnTheTick(3).is_a_run());
    assert!(WhatThisLookFound::DrainOnTheTick(3).is_a_run());
    assert!(WhatThisLookFound::RunOnWhatArrived.is_a_run());
    assert!(!WhatThisLookFound::WaitOnALinkBehind.is_a_run());
    assert!(!WhatThisLookFound::WaitWithAnInputQueued.is_a_run());
    assert!(!WhatThisLookFound::Wait.is_a_run());
    assert!(!WhatThisLookFound::FollowTheSteps.is_a_run());
}
