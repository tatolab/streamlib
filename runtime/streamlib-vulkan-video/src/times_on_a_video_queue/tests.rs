// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use super::ClockOfAQueue;

#[test]
fn a_time_is_counted_in_the_periods_of_the_queue_and_over_a_count_that_starts_again() {
    let clock = |valid_bits, nanoseconds_a_count| ClockOfAQueue {
        valid_bits,
        nanoseconds_a_count,
    };
    let two_milliseconds = Duration::from_millis(2);
    assert_eq!(
        clock(64, 32.0).between([1_000, 1_000 + 62_500]),
        two_milliseconds
    );
    assert_eq!(
        clock(36, 1.0).between([(1 << 36) - 500_000, 1_500_000]),
        two_milliseconds
    );
}
