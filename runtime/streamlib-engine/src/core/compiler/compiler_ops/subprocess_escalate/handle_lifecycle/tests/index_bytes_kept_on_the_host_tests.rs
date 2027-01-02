// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The index range check a draw passes once: what is read again and what is not.

use std::cell::RefCell;

use super::super::{IndexBytesKeptOnTheHost, IndexRangeChecked};
use crate::core::error::Error;

fn range_of_indices(first: u64, count: u64) -> IndexRangeChecked {
    IndexRangeChecked {
        read_start: first * 4,
        read_end: (first + count) * 4,
        index_byte_size: 4,
        vertex_offset: 0,
        vertices_readable: 100,
    }
}

/// Check `range` of `kept`'s buffer "indices", answering each stretch of its indices the check read:
/// how many of the range's are before it, and how many it is.
fn what_was_read_to_check(
    kept: &mut IndexBytesKeptOnTheHost,
    range: IndexRangeChecked,
) -> Vec<(u64, usize)> {
    let read = RefCell::new(Vec::new());
    kept.check_what_has_not_passed("indices", range, |indices_before, bytes| {
        read.borrow_mut().push((indices_before, bytes.len() / 4));
        Ok(())
    })
    .expect("the range fits the copy");
    read.into_inner()
}

/// Whether checking `range` of `kept`'s buffer "indices" read any of its bytes.
fn read_to_check(kept: &mut IndexBytesKeptOnTheHost, range: IndexRangeChecked) -> bool {
    !what_was_read_to_check(kept, range).is_empty()
}

fn refill(kept: &mut IndexBytesKeptOnTheHost, byte_offset: usize, byte_count: usize) {
    kept.host_copy_range_to_refill_forgetting_what_passed_there("indices", byte_offset, byte_count)
        .expect("the refill fits");
    kept.refilled("indices");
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
fn a_buffer_drawn_part_by_part_is_read_once_and_not_again_while_its_bytes_stay() {
    let mut kept = IndexBytesKeptOnTheHost::default();
    kept.keep_a_zeroed_copy("indices", 400);
    let parts = [(0, 30), (30, 50), (80, 20)];
    for (first, count) in parts {
        assert!(read_to_check(&mut kept, range_of_indices(first, count)));
    }
    for _frame in 0..3 {
        for (first, count) in parts {
            assert!(!read_to_check(&mut kept, range_of_indices(first, count)));
        }
        assert!(!read_to_check(&mut kept, range_of_indices(0, 100)));
    }
}

#[test]
fn only_the_indices_a_refill_wrote_are_read_again() {
    let mut kept = IndexBytesKeptOnTheHost::default();
    kept.keep_a_zeroed_copy("indices", 400);
    assert!(read_to_check(&mut kept, range_of_indices(0, 100)));
    // Bytes 42..50 are of the indices 10, 11 and 12.
    refill(&mut kept, 42, 8);
    assert!(!read_to_check(&mut kept, range_of_indices(0, 10)));
    assert!(!read_to_check(&mut kept, range_of_indices(13, 87)));
    assert_eq!(
        what_was_read_to_check(&mut kept, range_of_indices(5, 95)),
        [(5, 3)]
    );
    assert!(!read_to_check(&mut kept, range_of_indices(0, 100)));
    refill(&mut kept, 0, 400);
    assert_eq!(
        what_was_read_to_check(&mut kept, range_of_indices(0, 100)),
        [(0, 100)]
    );
}

#[test]
fn a_part_that_does_not_pass_is_read_again_each_time() {
    let mut kept = IndexBytesKeptOnTheHost::default();
    kept.keep_a_zeroed_copy("indices", 400);
    assert!(read_to_check(&mut kept, range_of_indices(0, 40)));
    for _frame in 0..2 {
        kept.check_what_has_not_passed("indices", range_of_indices(0, 100), |indices_before, _| {
            assert_eq!(indices_before, 40);
            Err(Error::GpuError("names no vertex".to_owned()))
        })
        .expect_err("the check of the rest fails");
    }
    assert!(!read_to_check(&mut kept, range_of_indices(0, 40)));
    assert_eq!(
        what_was_read_to_check(&mut kept, range_of_indices(0, 100)),
        [(40, 60)]
    );
}

#[test]
fn what_passed_read_between_the_indices_forgets_whole_ones_as_it_reads_them() {
    let mut kept = IndexBytesKeptOnTheHost::default();
    kept.keep_a_zeroed_copy("indices", 400);
    let between = |first: u64, count: u64| IndexRangeChecked {
        read_start: 2 + first * 4,
        read_end: 2 + (first + count) * 4,
        ..range_of_indices(0, 0)
    };
    assert!(read_to_check(&mut kept, between(0, 99)));
    // Bytes 0..4 are of the index of bytes 2..6, read this way.
    refill(&mut kept, 0, 4);
    assert_eq!(what_was_read_to_check(&mut kept, between(0, 99)), [(0, 1)]);
}

#[test]
fn a_refill_never_reported_written_refuses_every_draw_until_one_is() {
    let mut kept = IndexBytesKeptOnTheHost::default();
    kept.keep_a_zeroed_copy("indices", 400);
    assert!(read_to_check(&mut kept, range_of_indices(0, 100)));
    kept.host_copy_range_to_refill_forgetting_what_passed_there("indices", 0, 4)
        .expect("the refill fits");
    let refused = kept
        .check_what_has_not_passed("indices", range_of_indices(0, 100), |_, _| Ok(()))
        .expect_err("the copy may not hold what the buffer holds");
    assert!(
        refused
            .to_string()
            .contains("refills of bytes within 0..4 failed"),
        "{refused}"
    );
    kept.host_copy_range_to_refill_forgetting_what_passed_there("indices", 0, 4)
        .expect("the next refill fits");
    kept.refilled("indices");
    assert!(read_to_check(&mut kept, range_of_indices(0, 100)));
}

#[test]
fn a_refill_of_other_bytes_leaves_those_a_failed_refill_wrote_unconfirmed() {
    let mut kept = IndexBytesKeptOnTheHost::default();
    kept.keep_a_zeroed_copy("indices", 400);
    kept.host_copy_range_to_refill_forgetting_what_passed_there("indices", 0, 4)
        .expect("the failing refill fits");
    kept.host_copy_range_to_refill_forgetting_what_passed_there("indices", 10, 2)
        .expect("the next refill fits");
    kept.refilled("indices");
    let refused = kept
        .check_what_has_not_passed("indices", range_of_indices(0, 100), |_, _| Ok(()))
        .expect_err("bytes 0..4 are still unconfirmed");
    assert!(
        refused
            .to_string()
            .contains("refills of bytes within 0..4 failed"),
        "{refused}"
    );
    kept.host_copy_range_to_refill_forgetting_what_passed_there("indices", 0, 8)
        .expect("the refill covering them fits");
    kept.refilled("indices");
    assert!(read_to_check(&mut kept, range_of_indices(0, 100)));
}
