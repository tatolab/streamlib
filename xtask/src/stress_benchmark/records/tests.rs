// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn two_spans_share_the_time_both_hold() {
    let span = |began, ended| Span::new(began, ended).unwrap();
    assert_eq!(span(0, 10).overlap_ns(&span(5, 14)), 5);
    assert_eq!(span(0, 10).overlap_ns(&span(12, 14)), 0);
    assert_eq!(span(0, 10).overlap_ns(&span(2, 4)), 2);
    assert_eq!(span(3, 9).duration_ns(), 6);
}

#[test]
fn the_window_selects_the_records_taken_in_it_and_refuses_being_empty() {
    let at = |host_ns| InferenceRecord {
        model: "m".to_owned(),
        node_path: "M1".to_owned(),
        host_ns,
        ran: Span::new(0, 1).unwrap(),
    };
    let records = [at(5), at(10), at(19), at(20)];
    let window = MeasuredWindow::new(10, 20).unwrap();
    let selected: Vec<u64> = window
        .select(&records)
        .iter()
        .map(|record| record.host_ns)
        .collect();
    assert_eq!(selected, [10, 19]);
    assert!(MeasuredWindow::new(20, 20).is_err());
}
