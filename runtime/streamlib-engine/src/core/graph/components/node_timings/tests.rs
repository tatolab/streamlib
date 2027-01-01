// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const SECOND: u64 = NANOSECONDS_IN_A_SECOND;

/// The averages told at `now_ns` of names given a time each in `(name, ms, at_ns)`.
fn averages_at(now_ns: u64, times: &[(&str, f64, u64)]) -> Vec<(String, f64)> {
    let mut of_each_name: Vec<(&str, BlocksAndValuesOfOneNameBoardEntry)> = Vec::new();
    for &(name, ms, at_ns) in times {
        if !of_each_name.iter().any(|(given, _)| *given == name) {
            of_each_name.push((name, BlocksAndValuesOfOneNameBoardEntry::named(name)));
        }
        let (_, entry) = of_each_name
            .iter_mut()
            .find(|(given, _)| *given == name)
            .unwrap();
        let elapsed_ns = (ms * 1e6) as u64;
        entry.count_a_block(at_ns, elapsed_ns, elapsed_ns);
    }
    let of_each_name: Vec<_> = of_each_name.into_iter().map(|(_, entry)| entry).collect();
    average_of_each_name_in_the_newest_second_ended_by(now_ns, &of_each_name)
}

fn told(averages: &[(&str, f64)]) -> Vec<(String, f64)> {
    averages
        .iter()
        .map(|(name, ms)| ((*name).to_owned(), *ms))
        .collect()
}

/// Fail-without-fix: tell each time as it comes, or keep the last averages once the node stops, and
/// `graph` shows one frame's time or a stale one.
#[test]
fn a_node_shows_the_averages_of_the_last_second_it_timed_anything_in_until_it_stops() {
    let times = [
        ("frame", 10.0, 0),
        ("shadow", 2.0, 0),
        ("frame", 14.0, SECOND / 2),
        ("shadow", 4.0, SECOND - 1),
        ("shadow", 1.0, SECOND),
    ];
    assert_eq!(averages_at(SECOND - 1, &times), []);
    let first_second = told(&[("frame", 12.0), ("shadow", 3.0)]);
    assert_eq!(averages_at(SECOND, &times), first_second);
    assert_eq!(averages_at(2 * SECOND - 1, &times), first_second);
    assert_eq!(averages_at(2 * SECOND, &times), told(&[("shadow", 1.0)]));
    assert_eq!(
        averages_at(4 * SECOND - 1, &times),
        told(&[("shadow", 1.0)])
    );
    assert_eq!(averages_at(4 * SECOND, &times), []);
}
