// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::mem::{align_of, offset_of, size_of};

use super::*;

type Entry = BlocksAndValuesOfOneNameBoardEntry;
const SECOND: u64 = NANOSECONDS_IN_A_SECOND;

#[test]
fn an_entry_is_its_name_its_values_then_two_seconds_under_its_pinned_name() {
    type Second = BlocksOfOneNameInOneSecond;
    assert_eq!((size_of::<Second>(), align_of::<Second>()), (392, 8));
    assert_eq!(
        [
            offset_of!(Second, second),
            offset_of!(Second, blocks),
            offset_of!(Second, total_ns),
            offset_of!(Second, own_ns),
            offset_of!(Second, longest_ns),
            offset_of!(Second, count_of_each_length),
        ],
        [0, 8, 16, 24, 32, 40]
    );
    assert_eq!((size_of::<Entry>(), align_of::<Entry>()), (864, 8));
    assert_eq!(
        [
            offset_of!(Entry, name),
            offset_of!(Entry, values_reported),
            offset_of!(Entry, last_value),
            offset_of!(Entry, latest_second),
            offset_of!(Entry, second_before),
        ],
        [0, 64, 72, 80, 472]
    );
    assert_eq!(
        // SAFETY: reads the pinned names; the layouts they vouch for are asserted above.
        unsafe {
            (
                <Second as ZeroCopySend>::type_name(),
                <Entry as ZeroCopySend>::type_name(),
            )
        },
        (
            "BlocksOfOneNameInOneSecond",
            "BlocksAndValuesOfOneNameBoardEntry"
        )
    );
}

#[test]
fn a_name_too_long_is_cut_between_two_characters_and_none_is_read_before_it_is_written() {
    assert_eq!(Entry::default().name_written(), None);
    assert_eq!(
        Entry::named("find people").name_written().as_deref(),
        Some("find people")
    );
    let one_byte_too_long = format!("{}é", "x".repeat(63));
    assert_eq!(
        Entry::named(&one_byte_too_long).name_written(),
        Some("x".repeat(63))
    );
    assert!(Entry::holds_the_name("find people"));
    for refused in ["", "a\0b", one_byte_too_long.as_str()] {
        assert!(!Entry::holds_the_name(refused), "{refused:?}");
    }
}

#[test]
fn the_blocks_of_a_second_are_told_by_their_median_and_longest_once_it_ended() {
    let mut entry = Entry::named("find people");
    assert!(!entry.a_block_finished());
    for elapsed_ms in [2, 2, 2, 40] {
        let elapsed_ns = elapsed_ms * 1_000_000;
        entry.count_a_block(5 * SECOND + elapsed_ms, elapsed_ns, elapsed_ns / 2);
    }
    entry.count_a_block(6 * SECOND, 7_000_000, 7_000_000);
    // Counted late, by another thread.
    entry.count_a_block(6 * SECOND - 1, 1_000_000, 0);

    let fifth = entry.in_the_second_that_ended_at(6 * SECOND).unwrap();
    assert_eq!(
        (fifth.blocks, fifth.total_ns, fifth.own_ns, fifth.longest_ns),
        (5, 47_000_000, 23_000_000, 40_000_000)
    );
    assert!((1_880_000..=2_120_000).contains(&fifth.median_ns()));
    assert_eq!(
        entry
            .in_the_second_that_ended_at(7 * SECOND)
            .map(|sixth| (sixth.blocks, sixth.median_ns())),
        Some((1, 7_000_000))
    );

    // Late too, after a while in which none finished.
    entry.count_a_block(20 * SECOND, 3_000_000, 0);
    entry.count_a_block(20 * SECOND - 1, 2_000_000, 0);
    assert_eq!(
        [20, 21].map(|ended| entry
            .in_the_second_that_ended_at(ended * SECOND)
            .map(|second| second.longest_ns)),
        [Some(2_000_000), Some(3_000_000)]
    );
    assert_eq!(entry.in_the_second_that_ended_at(8 * SECOND), None);
    entry.count_a_block(9 * SECOND, 1, 1);
    entry.count_a_block(5 * SECOND, 1, 1);
    assert_eq!(entry.in_the_second_that_ended_at(6 * SECOND), None);
    assert!(entry.a_block_finished());
}

#[test]
fn the_last_value_is_kept_however_long_ago_it_was_reported() {
    let mut entry = Entry::named("people");
    assert_eq!(entry.last_value(), None);
    entry.note_a_value(3.0);
    entry.note_a_value(0.0);
    entry.count_a_block(9 * SECOND, 1, 1);
    assert_eq!(entry.last_value(), Some(0.0));
}

#[test]
fn an_entry_until_a_second_ended_leaves_out_what_finished_since() {
    let mut entry = Entry::named("find people");
    entry.note_a_value(3.0);
    entry.count_a_block(5 * SECOND, 1_000_000, 0);
    let fifth_alone = entry;
    entry.count_a_block(6 * SECOND, 2_000_000, 0);

    assert_eq!(entry.until_the_second_that_ended_at(7 * SECOND), entry);
    assert_eq!(
        entry.until_the_second_that_ended_at(6 * SECOND),
        fifth_alone
    );
    let before_any = fifth_alone.until_the_second_that_ended_at(5 * SECOND);
    assert!(!before_any.a_block_finished());
    assert_eq!(before_any.last_value(), Some(3.0));
}
