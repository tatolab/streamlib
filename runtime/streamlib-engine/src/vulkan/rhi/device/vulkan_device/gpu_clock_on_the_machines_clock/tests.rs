// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// A video queue's timestamps on an NVIDIA card: 32 bits of nanoseconds, which wrap every 4.29 s.
const WRAPPING_TICKS: TicksOfAQueuesTimestamps = TicksOfAQueuesTimestamps {
    nanoseconds_per_tick: 1.0,
    valid_bits_mask: u32::MAX as u64,
};

fn read_at(gpu_ticks: u64, machine_ns: u64) -> BothClocksRead {
    BothClocksRead {
        gpu_ticks,
        machine_ns,
        off_by_at_most_ns: 100,
    }
}

#[test]
fn a_timestamp_is_placed_before_or_after_the_reading_by_the_length_of_a_tick() {
    let ticks = TicksOfAQueuesTimestamps {
        nanoseconds_per_tick: 41.5,
        valid_bits_mask: u64::MAX,
    };
    let read = read_at(1_000, 50_000);
    assert_eq!(read.machine_ns_at(1_002, ticks), 50_083);
    assert_eq!(read.machine_ns_at(998, ticks), 49_917);
}

#[test]
fn a_timestamp_is_placed_across_a_wrap_of_the_bits_its_queue_writes() {
    // The GPU's clock is read whole, past what the queue's timestamps hold of it.
    let read = read_at((7 << 32) | u64::from(u32::MAX - 9), 1_000_000);
    assert_eq!(read.machine_ns_at(10, WRAPPING_TICKS), 1_000_020);
    let read = read_at((8 << 32) | 10, 1_000_000);
    assert_eq!(
        read.machine_ns_at(u64::from(u32::MAX - 9), WRAPPING_TICKS),
        999_980
    );
}

#[test]
fn a_moment_further_from_the_reading_may_be_further_off() {
    let read = read_at(0, 1_000_000_000);
    assert_eq!(read.off_by_at_most_ns_at(1_000_000_000), 600);
    assert_eq!(read.off_by_at_most_ns_at(900_000_000), 100 + 101 * 500);
    assert_eq!(read.off_by_at_most_ns_at(1_100_000_000), 100 + 101 * 500);
}

#[test]
fn a_timestamp_older_than_half_a_wrap_of_its_bits_is_not_placed() {
    assert!(WRAPPING_TICKS.place_a_timestamp_written_within(Duration::from_secs(2)));
    assert!(!WRAPPING_TICKS.place_a_timestamp_written_within(Duration::from_millis(2_100)));
    let whole = TicksOfAQueuesTimestamps {
        nanoseconds_per_tick: 1.0,
        valid_bits_mask: u64::MAX,
    };
    assert!(whole.place_a_timestamp_written_within(Duration::from_secs(86_400)));
}
