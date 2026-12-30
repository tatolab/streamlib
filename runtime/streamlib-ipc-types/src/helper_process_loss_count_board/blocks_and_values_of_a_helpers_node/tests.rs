// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::mem::{align_of, offset_of, size_of};

use super::*;
use crate::HelperProcessLossCountBoardKey;

#[test]
fn a_block_or_value_is_six_eight_byte_fields_then_six_u32s_under_its_pinned_name() {
    type Entry = HelperProcessBlockOrValueOfItsNode;
    assert_eq!((size_of::<Entry>(), align_of::<Entry>()), (72, 8));
    assert_eq!(
        [
            offset_of!(Entry, at_monotonic_ns),
            offset_of!(Entry, elapsed_ns),
            offset_of!(Entry, thread_processor_time_ns),
            offset_of!(Entry, value),
            offset_of!(Entry, tick_index),
            offset_of!(Entry, beat_epoch),
            offset_of!(Entry, what_its_tick_counts),
            offset_of!(Entry, name_number),
            offset_of!(Entry, lane),
            offset_of!(Entry, what_it_is),
            offset_of!(Entry, its_thread_processor_time_was_measured),
            offset_of!(Entry, reserved),
        ],
        [0, 8, 16, 24, 32, 40, 48, 52, 56, 60, 64, 68]
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <Entry as ZeroCopySend>::type_name() },
        "HelperProcessBlockOrValueOfItsNode"
    );
}

#[test]
fn a_page_of_blocks_and_values_is_its_counts_then_those_under_its_pinned_name() {
    type Page = HelperProcessBlocksAndValuesPageBoardEntry;
    assert_eq!(
        (size_of::<Page>(), align_of::<Page>()),
        (16 + 72 * BLOCKS_AND_VALUES_A_BOARD_PAGE_HOLDS, 8)
    );
    assert_eq!(
        [
            offset_of!(Page, written_before_this_page),
            offset_of!(Page, written_on_this_page),
            offset_of!(Page, left_out_so_far),
            offset_of!(Page, blocks_and_values),
        ],
        [0, 8, 12, 16]
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <Page as ZeroCopySend>::type_name() },
        "HelperProcessBlocksAndValuesPageBoardEntry"
    );
}

#[test]
fn a_name_is_64_bytes_and_one_too_long_is_cut_between_two_characters() {
    type Name = HelperProcessNameOfABlockOrValueBoardEntry;
    assert_eq!((size_of::<Name>(), align_of::<Name>()), (64, 1));
    assert_eq!(offset_of!(Name, name), 0);
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <Name as ZeroCopySend>::type_name() },
        "HelperProcessNameOfABlockOrValueBoardEntry"
    );
    assert_eq!(Name::holding("find people").name_written(), "find people");
    let one_byte_too_long = format!("{}é", "x".repeat(63));
    assert_eq!(
        Name::holding(&one_byte_too_long).name_written(),
        "x".repeat(63)
    );
}

#[test]
fn names_pages_and_blocks_under_way_are_each_in_a_section_of_their_own() {
    let keys = [
        HelperProcessLossCountBoardKey::finished_node_runs_page(0),
        HelperProcessLossCountBoardKey::name_of_a_block_or_value(0),
        HelperProcessLossCountBoardKey::blocks_and_values_page(0),
        HelperProcessLossCountBoardKey::block_under_way(0),
    ];
    for (index, key) in keys.iter().enumerate() {
        assert!(!keys[..index].contains(key), "{key:?}");
    }
}
