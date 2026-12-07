// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const SECOND: u64 = NODE_TIMINGS_AVERAGED_OVER_NS;

/// Fail-without-fix: show each report as it comes, or keep the last
/// averages once the node stops, and `graph` shows a frame's time or a
/// stale one rather than the last second's average.
#[test]
fn a_node_in_this_process_shows_each_seconds_averages_until_it_stops_reporting() {
    let timings = NodeTimingsReportedInThisProcess::default();
    timings.note_a_node_timing_at("frame", 10.0, 0).unwrap();
    timings
        .note_a_node_timing_at("frame", 14.0, SECOND / 2)
        .unwrap();
    assert!(timings.node_timings_at(SECOND / 2).is_empty());

    timings
        .note_a_node_timing_at("frame", 12.0, SECOND)
        .unwrap();
    assert_eq!(
        timings.node_timings_at(SECOND),
        vec![("frame".to_string(), 12.0)]
    );

    assert!(
        timings
            .node_timings_at(SECOND + NODE_TIMINGS_SHOWN_FOR_NS + 1)
            .is_empty(),
        "a node that stopped reporting shows no stale averages"
    );
}

#[test]
fn a_node_in_this_process_is_refused_what_a_helpers_board_would_refuse() {
    let timings = NodeTimingsReportedInThisProcess::default();
    assert!(timings.note_a_node_timing_at("", 1.0, 0).is_err());
    assert!(timings.note_a_node_timing_at("frame\0x", 1.0, 0).is_err());
    assert!(
        timings
            .note_a_node_timing_at("frame", f64::INFINITY, 0)
            .is_err()
    );
}
