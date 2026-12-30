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

/// Fail-without-fix: 24 blocks a node timed take every name, and its next `report_timing` is
/// refused, which fails the node.
#[test]
fn a_timing_a_node_reports_takes_the_place_of_a_blocks_where_the_names_are_taken() {
    let mut averaging = NodeTimingsAveragedOverASecond::default();
    averaging.the_seconds_averages_if_it_ended(0);
    for block in 0..=NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS {
        averaging.add_the_time_of_a_block(&format!("block {block}"), 1.0);
    }
    averaging.add_a_report("block 0", 3.0).unwrap();
    averaging.add_a_report("frame", 5.0).unwrap();
    let averages = averaging
        .the_seconds_averages_if_it_ended(NODE_TIMINGS_AVERAGED_OVER_NS)
        .unwrap();
    assert_eq!(
        averages.len(),
        NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS
    );
    assert_eq!(averages[0], ("block 0".to_owned(), 2.0));
    assert_eq!(averages.last(), Some(&("frame".to_owned(), 5.0)));
    for report in 2..NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS {
        averaging
            .add_a_report(&format!("report {report}"), 1.0)
            .unwrap();
    }
    assert!(
        averaging.add_a_report("one too many", 1.0).is_err(),
        "one the node reported is never given up"
    );
}
