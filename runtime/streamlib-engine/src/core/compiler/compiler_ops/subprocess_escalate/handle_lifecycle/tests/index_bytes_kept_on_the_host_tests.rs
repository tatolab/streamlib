// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The index range check a draw passes once: what is read again and what is not.

use std::cell::Cell;

use super::super::{IndexBytesKeptOnTheHost, IndexRangeChecked};

fn range_of_indices(first: u64, count: u64) -> IndexRangeChecked {
    IndexRangeChecked {
        read_start: first * 4,
        read_end: (first + count) * 4,
        index_byte_size: 4,
        vertex_offset: 0,
        vertices_readable: 100,
    }
}

/// Check `range` of `kept`'s buffer "indices", answering whether the check read its bytes.
fn read_to_check(kept: &mut IndexBytesKeptOnTheHost, range: IndexRangeChecked) -> bool {
    let read = Cell::new(false);
    kept.check_unless_already_passed("indices", range, |_| {
        read.set(true);
        Ok(())
    })
    .expect("the range fits the copy");
    read.get()
}

#[test]
fn a_part_of_the_whole_buffer_passes_without_a_read_and_the_whole_stays_passed() {
    let mut kept = IndexBytesKeptOnTheHost::default();
    kept.keep_a_zeroed_copy("indices", 400);
    assert!(read_to_check(&mut kept, range_of_indices(0, 100)));
    for _frame in 0..3 {
        assert!(!read_to_check(&mut kept, range_of_indices(60, 24)));
        assert!(!read_to_check(&mut kept, range_of_indices(0, 100)));
    }
}

#[test]
fn a_range_reaching_past_the_one_passed_or_against_other_vertices_is_read() {
    let mut kept = IndexBytesKeptOnTheHost::default();
    kept.keep_a_zeroed_copy("indices", 400);
    assert!(read_to_check(&mut kept, range_of_indices(10, 50)));
    assert!(read_to_check(&mut kept, range_of_indices(0, 100)));
    let fewer_vertices = IndexRangeChecked {
        vertices_readable: 10,
        ..range_of_indices(0, 100)
    };
    assert!(read_to_check(&mut kept, fewer_vertices));
}

#[test]
fn a_range_starting_between_indices_of_the_one_passed_is_read() {
    let mut kept = IndexBytesKeptOnTheHost::default();
    kept.keep_a_zeroed_copy("indices", 400);
    assert!(read_to_check(&mut kept, range_of_indices(0, 100)));
    let between = IndexRangeChecked {
        read_start: 6,
        read_end: 46,
        ..range_of_indices(0, 100)
    };
    assert!(read_to_check(&mut kept, between));
}

#[test]
fn a_refill_forgets_the_range_passed() {
    let mut kept = IndexBytesKeptOnTheHost::default();
    kept.keep_a_zeroed_copy("indices", 400);
    assert!(read_to_check(&mut kept, range_of_indices(0, 100)));
    kept.host_copy_range_to_refill_forgetting_the_last_check("indices", 0, 4)
        .expect("the refill fits");
    assert!(read_to_check(&mut kept, range_of_indices(60, 24)));
}
