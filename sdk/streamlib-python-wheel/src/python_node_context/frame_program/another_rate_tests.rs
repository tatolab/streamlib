// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which frames a run reads as another rate's.

use super::frame::is_of_another_rate;
use streamlib::sdk::execution::continuous_schedule::{TickOfARun, WhatTheTickCounts};
use streamlib_gpu_frame_import_client::BeatOfTheMessageThatBroughtAFrame;

fn a_run_on(index: i64, counts: WhatTheTickCounts) -> Option<TickOfARun> {
    Some(TickOfARun {
        index,
        pace_ns: 0,
        dt_ns: 0,
        ticks_skipped: 0,
        counts,
    })
}

fn brought_on(tick: Option<i64>) -> Option<BeatOfTheMessageThatBroughtAFrame> {
    Some(BeatOfTheMessageThatBroughtAFrame {
        tick,
        follows_the_tick_before: false,
    })
}

/// Red with a frame of the run's own tick taken for another rate's: a node
/// fed by one on its own beat would draw a frame behind it.
#[test]
fn a_frame_of_the_runs_own_tick_is_of_its_rate_and_any_other_message_s_is_not() {
    let on_the_beat = a_run_on(8, WhatTheTickCounts::TheProjectsBeat);
    assert!(!is_of_another_rate(brought_on(Some(8)), on_the_beat));
    assert!(is_of_another_rate(brought_on(Some(5)), on_the_beat));
    assert!(is_of_another_rate(brought_on(None), on_the_beat));
    let following = a_run_on(8, WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs);
    assert!(!is_of_another_rate(brought_on(Some(8)), following));
    assert!(is_of_another_rate(brought_on(None), following));
    assert!(
        is_of_another_rate(
            brought_on(Some(8)),
            a_run_on(8, WhatTheTickCounts::AnIntervalOfItsOwn)
        ),
        "a count of the node's own runs is no tick of the beat"
    );
}

/// Red with the run's own tick alone taken for its rate: a node fed back
/// what it drew the tick before would draw over the frame before that one,
/// and only where the GPU is slow.
#[test]
fn a_frame_fed_back_from_the_tick_before_is_of_its_rate() {
    let fed_back = Some(BeatOfTheMessageThatBroughtAFrame {
        tick: Some(7),
        follows_the_tick_before: true,
    });
    assert!(!is_of_another_rate(
        fed_back,
        a_run_on(8, WhatTheTickCounts::TheProjectsBeat)
    ));
    assert!(is_of_another_rate(
        fed_back,
        a_run_on(8, WhatTheTickCounts::AnIntervalOfItsOwn)
    ));
}

/// Red with a run on no tick taken for a beat's: a node an arriving frame
/// started would draw the frame before the one that started it.
#[test]
fn a_node_s_own_frame_and_the_one_that_started_its_run_are_of_its_rate() {
    assert!(!is_of_another_rate(
        None,
        a_run_on(8, WhatTheTickCounts::TheProjectsBeat)
    ));
    assert!(!is_of_another_rate(brought_on(None), None));
    assert!(!is_of_another_rate(brought_on(Some(8)), None));
}
