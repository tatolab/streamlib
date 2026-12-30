// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use super::{HistogramOfTheLastSeconds, NANOSECONDS_A_SECOND, place_of_the_length};

fn is_within_a_sixteenth(told: Duration, of: Duration) -> bool {
    told.abs_diff(of) <= of / 16 + Duration::from_nanos(1)
}

/// Fail-without-fix: count lengths apart unevenly, and a time is told as another by more than a
/// sixteenth of itself.
#[test]
fn a_time_is_told_within_a_sixteenth_of_itself() {
    for microseconds in [2, 3, 7, 40, 129, 999, 4_132, 16_667, 250_000, 3_900_000] {
        let time = Duration::from_micros(microseconds);
        let mut histogram = HistogramOfTheLastSeconds::default();
        histogram.add(time, 0);

        let told = histogram.told_at(0).unwrap();

        assert_eq!(told.average, time);
        assert!(
            is_within_a_sixteenth(told.median, time),
            "{time:?} {told:?}"
        );
    }
}

#[test]
fn a_time_past_the_longest_and_one_below_the_shortest_have_a_place() {
    assert_eq!(place_of_the_length(Duration::ZERO), 0);
    assert_eq!(
        place_of_the_length(Duration::from_secs(4_000)),
        super::LENGTHS_TOLD_APART - 1
    );
}

/// Fail-without-fix: take either percentile from the average, and a run in fifty that takes ten
/// times as long is told by neither.
#[test]
fn the_slowest_runs_show_in_the_99th_percentile_and_leave_the_median() {
    let mut histogram = HistogramOfTheLastSeconds::default();
    let (usual, slow) = (Duration::from_millis(2), Duration::from_millis(20));
    for run in 0..100 {
        histogram.add(if run % 50 == 0 { slow } else { usual }, 0);
    }

    let told = histogram.told_at(0).unwrap();

    assert!(is_within_a_sixteenth(told.median, usual), "{told:?}");
    assert!(
        is_within_a_sixteenth(told.ninety_ninth_percentile, slow),
        "{told:?}"
    );
}

/// Fail-without-fix: average all that is held, and a change shows only once ten seconds are over;
/// keep a second past the ten, and the slow one shows for good.
#[test]
fn the_average_is_of_the_newest_whole_second_and_what_is_ten_seconds_old_is_gone() {
    let mut histogram = HistogramOfTheLastSeconds::default();
    let at = |second: u64| second * NANOSECONDS_A_SECOND;
    histogram.add(Duration::from_millis(100), at(0));
    for second in 1..10 {
        histogram.add(Duration::from_millis(second), at(second));
    }

    let with_the_slow_one = histogram.told_at(at(9)).unwrap();
    assert_eq!(with_the_slow_one.average, Duration::from_millis(8));
    assert!(with_the_slow_one.ninety_ninth_percentile > Duration::from_millis(90));

    let without_it = histogram.told_at(at(10)).unwrap();
    assert_eq!(without_it.average, Duration::from_millis(9));
    assert!(without_it.ninety_ninth_percentile < Duration::from_millis(10));

    assert_eq!(histogram.told_at(at(19)), None);
}
