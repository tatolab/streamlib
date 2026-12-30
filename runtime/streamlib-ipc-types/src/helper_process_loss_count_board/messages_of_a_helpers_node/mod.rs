// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use iceoryx2::prelude::*;

use super::text_of_a_zero_padded_name;

/// The most UTF-8 bytes of a channel's or an input's name a message's entry holds.
pub const BYTES_ONE_NAME_OF_A_MESSAGES_WAY_HOLDS: usize = 64;

/// The pages of messages one board holds: with [`MESSAGES_A_BOARD_PAGE_HOLDS`], more than a node
/// with 64 links at 60 a second sends or reads between two of a recording's writes.
pub const MESSAGES_PAGES_A_BOARD_HOLDS: usize = 128;

/// The messages one page holds.
pub const MESSAGES_A_BOARD_PAGE_HOLDS: usize = 16;

/// [`HelperProcessMessageOfItsNode::what_became_of_it`] for one the node sent.
pub const A_MESSAGE_A_HELPERS_NODE_SENT: u32 = 0;

/// [`HelperProcessMessageOfItsNode::what_became_of_it`] for one the node read.
pub const A_MESSAGE_A_HELPERS_NODE_READ: u32 = 1;

/// [`HelperProcessMessageOfItsNode::what_became_of_it`] for ones an input passed over for a newer
/// one.
pub const MESSAGES_A_HELPERS_NODE_PASSED_OVER: u32 = 2;

/// [`HelperProcessMessageOfItsNode::what_became_of_it`] for ones lost on their way to an input.
pub const MESSAGES_A_HELPERS_NODE_LOST: u32 = 3;

/// [`HelperProcessMessageOfItsNode::what_became_of_it`] for ones a run sent or read past the most
/// that are recorded of one run.
pub const MESSAGES_PAST_THE_MOST_RECORDED_OF_A_RUN: u32 = 4;

/// What became of a message, or of several at once, at a helper's node, as the helper wrote it for
/// the recording its project is under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ZeroCopySend)]
#[type_name("HelperProcessMessageOfItsNode")]
#[repr(C)]
pub struct HelperProcessMessageOfItsNode {
    /// When, on the machine's monotonic clock.
    pub at_monotonic_ns: u64,
    /// When the run it was sent or read in began, on that clock; zero for one in no recorded run.
    pub its_run_began_at_monotonic_ns: u64,
    /// What the message is known by on its link; zero unless it was sent or read.
    pub on_its_link: u64,
    /// How many messages this says it of.
    pub messages: u64,
    /// One of the `*MESSAGE*` values.
    pub what_became_of_it: u32,
    /// Zero; keeps the entry free of padding.
    pub reserved: u32,
    /// The channel it was on, in UTF-8, zero-padded; all zero for one in a recorded run.
    pub channel: [u8; BYTES_ONE_NAME_OF_A_MESSAGES_WAY_HOLDS],
    /// The input it was for, in UTF-8, zero-padded; all zero for one sent or in a recorded run.
    pub input: [u8; BYTES_ONE_NAME_OF_A_MESSAGES_WAY_HOLDS],
}

impl Default for HelperProcessMessageOfItsNode {
    fn default() -> Self {
        Self {
            at_monotonic_ns: 0,
            its_run_began_at_monotonic_ns: 0,
            on_its_link: 0,
            messages: 0,
            what_became_of_it: A_MESSAGE_A_HELPERS_NODE_SENT,
            reserved: 0,
            channel: [0; BYTES_ONE_NAME_OF_A_MESSAGES_WAY_HOLDS],
            input: [0; BYTES_ONE_NAME_OF_A_MESSAGES_WAY_HOLDS],
        }
    }
}

impl HelperProcessMessageOfItsNode {
    /// As much of `name` as an entry holds.
    pub fn name_that_fits(name: &str) -> [u8; BYTES_ONE_NAME_OF_A_MESSAGES_WAY_HOLDS] {
        let mut held = [0; BYTES_ONE_NAME_OF_A_MESSAGES_WAY_HOLDS];
        let fits = name.floor_char_boundary(BYTES_ONE_NAME_OF_A_MESSAGES_WAY_HOLDS);
        held[..fits].copy_from_slice(&name.as_bytes()[..fits]);
        held
    }

    /// The channel it was on, as its helper wrote it.
    pub fn channel_written(&self) -> String {
        text_of_a_zero_padded_name(&self.channel)
    }

    /// The input it was for, as its helper wrote it.
    pub fn input_written(&self) -> String {
        text_of_a_zero_padded_name(&self.input)
    }
}

/// One page of the messages of a helper's node while its project was recorded, filled as
/// [`HelperProcessFinishedNodeRunsPageBoardEntry`](super::HelperProcessFinishedNodeRunsPageBoardEntry)
/// is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("HelperProcessMessagesPageBoardEntry")]
#[repr(C)]
pub struct HelperProcessMessagesPageBoardEntry {
    /// How many the helper wrote before the first of this page.
    pub written_before_this_page: u64,
    /// How many of `messages` are written, the oldest first.
    pub written_on_this_page: u32,
    /// Zero; keeps the entry free of padding.
    pub reserved: u32,
    /// Those written, then ones left of an earlier page or zero.
    pub messages: [HelperProcessMessageOfItsNode; MESSAGES_A_BOARD_PAGE_HOLDS],
}

#[cfg(test)]
mod tests;
