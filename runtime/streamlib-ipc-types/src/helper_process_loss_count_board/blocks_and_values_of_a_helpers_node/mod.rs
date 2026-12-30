// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use iceoryx2::prelude::*;

use super::text_of_a_zero_padded_name;

/// The most UTF-8 bytes a name a node gives a block, a value or a timing holds.
pub const BYTES_ONE_NAME_A_NODE_GIVES_HOLDS: usize = 64;

/// The most names of blocks and values one board holds.
pub const NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS: usize = 256;

/// The pages of finished blocks and values one board holds: with
/// [`BLOCKS_AND_VALUES_A_BOARD_PAGE_HOLDS`], as many as a node finishing 40,000 a second does
/// between two of a recording's writes.
pub const BLOCKS_AND_VALUES_PAGES_A_BOARD_HOLDS: usize = 128;

/// The finished blocks and values one page holds.
pub const BLOCKS_AND_VALUES_A_BOARD_PAGE_HOLDS: usize = 32;

/// The most blocks one board holds the beginnings of at once.
pub const BLOCKS_UNDER_WAY_A_BOARD_HOLDS: usize = 64;

/// A name a helper's node gave a block or a value, in UTF-8, zero-padded; all zero until written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ZeroCopySend)]
#[type_name("HelperProcessNameOfABlockOrValueBoardEntry")]
#[repr(C)]
pub struct HelperProcessNameOfABlockOrValueBoardEntry {
    /// Zero from the end of the name on.
    pub name: [u8; BYTES_ONE_NAME_A_NODE_GIVES_HOLDS],
}

impl Default for HelperProcessNameOfABlockOrValueBoardEntry {
    fn default() -> Self {
        Self {
            name: [0; BYTES_ONE_NAME_A_NODE_GIVES_HOLDS],
        }
    }
}

impl HelperProcessNameOfABlockOrValueBoardEntry {
    /// The entry holding as much of `name` as fits.
    pub fn holding(name: &str) -> Self {
        let mut entry = Self::default();
        let fits = name.floor_char_boundary(BYTES_ONE_NAME_A_NODE_GIVES_HOLDS);
        entry.name[..fits].copy_from_slice(&name.as_bytes()[..fits]);
        entry
    }

    /// The name as its helper wrote it.
    pub fn name_written(&self) -> String {
        text_of_a_zero_padded_name(&self.name)
    }
}

/// [`HelperProcessBlockOrValueOfItsNode::what_it_is`] for a block.
pub const A_BLOCK_OF_A_HELPERS_NODE: u32 = 0;

/// [`HelperProcessBlockOrValueOfItsNode::what_it_is`] for a block that raised.
pub const A_BLOCK_OF_A_HELPERS_NODE_THAT_RAISED: u32 = 1;

/// [`HelperProcessBlockOrValueOfItsNode::what_it_is`] for a value.
pub const A_VALUE_OF_A_HELPERS_NODE: u32 = 2;

/// A block a helper's node timed, or a value it reported, as the helper wrote it.
#[derive(Clone, Copy, Debug, Default, PartialEq, ZeroCopySend)]
#[type_name("HelperProcessBlockOrValueOfItsNode")]
#[repr(C)]
pub struct HelperProcessBlockOrValueOfItsNode {
    /// When the block began or the value was reported, on the machine's monotonic clock; zero
    /// where the entry holds none.
    pub at_monotonic_ns: u64,
    /// How long the block took; zero for a value, and for a block still under way.
    pub elapsed_ns: u64,
    /// The processor time its thread spent in the block; zero unless measured.
    pub thread_processor_time_ns: u64,
    /// The value; zero for a block.
    pub value: f64,
    /// The index of the tick of the run it was in; zero on no tick.
    pub tick_index: i64,
    /// Which of the ways the project's beat was driven; zero on no tick.
    pub beat_epoch: u64,
    /// One of the `FINISHED_NODE_RUN_ON_*` values.
    pub what_its_tick_counts: u32,
    /// The number of its name on the board; [`NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS`] for one
    /// whose name came after the board was full of them.
    pub name_number: u32,
    /// Which of the node's lanes the block is on: blocks on one are apart or one inside the other.
    pub lane: u32,
    /// One of the `*_OF_A_HELPERS_NODE*` values.
    pub what_it_is: u32,
    /// One when `thread_processor_time_ns` was measured, zero otherwise.
    pub its_thread_processor_time_was_measured: u32,
    /// Zero; keeps the entry free of padding.
    pub reserved: u32,
}

/// One page of the blocks and values a helper's node finished while its project was recorded,
/// filled as [`HelperProcessFinishedNodeRunsPageBoardEntry`](super::HelperProcessFinishedNodeRunsPageBoardEntry)
/// is.
#[derive(Clone, Copy, Debug, Default, PartialEq, ZeroCopySend)]
#[type_name("HelperProcessBlocksAndValuesPageBoardEntry")]
#[repr(C)]
pub struct HelperProcessBlocksAndValuesPageBoardEntry {
    /// How many the helper wrote before the first of this page.
    pub written_before_this_page: u64,
    /// How many of `blocks_and_values` are written, the oldest first.
    pub written_on_this_page: u32,
    /// How many the helper left out for want of room by the time it last wrote this page.
    pub left_out_so_far: u32,
    /// Those written, then ones left of an earlier page or zero.
    pub blocks_and_values:
        [HelperProcessBlockOrValueOfItsNode; BLOCKS_AND_VALUES_A_BOARD_PAGE_HOLDS],
}

#[cfg(test)]
mod tests;
