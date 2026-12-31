// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the blocks and values of a node that go by one name came to in each of the last seconds, in
//! as many bytes however many there are.

use iceoryx2::prelude::*;

use super::blocks_and_values_of_a_helpers_node::BYTES_ONE_NAME_A_NODE_GIVES_HOLDS;
use super::messages_of_a_link::NANOSECONDS_IN_A_SECOND;
use super::{CountOfEachLengthOfTime, text_of_a_zero_padded_name};

/// The blocks of one name that finished in one whole second of the machine's monotonic clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("BlocksOfOneNameInOneSecond")]
#[repr(C)]
pub struct BlocksOfOneNameInOneSecond {
    /// Which second, counted from the clock's start.
    second: u64,
    /// How many finished; zero before any did, when the rest says nothing.
    pub blocks: u64,
    pub total_ns: u64,
    /// What of `total_ns` was not spent in other blocks inside them.
    pub own_ns: u64,
    pub longest_ns: u64,
    count_of_each_length: CountOfEachLengthOfTime,
}

impl BlocksOfOneNameInOneSecond {
    fn numbered(second: u64) -> Self {
        Self {
            second,
            ..Self::default()
        }
    }

    /// The nanoseconds half of the blocks were within, to about a sixteenth.
    pub fn median_ns(&self) -> u64 {
        CountOfEachLengthOfTime::nanoseconds_as_many_were_within([&self.count_of_each_length], 50)
            .min(self.longest_ns)
    }

    fn count(&mut self, elapsed_ns: u64, own_ns: u64) {
        self.blocks += 1;
        self.total_ns = self.total_ns.saturating_add(elapsed_ns);
        self.own_ns = self.own_ns.saturating_add(own_ns);
        self.longest_ns = self.longest_ns.max(elapsed_ns);
        self.count_of_each_length.count(elapsed_ns);
    }
}

/// The blocks and values of a node that go by one name, as whoever runs the node writes them: its
/// blocks in each of the last two seconds one finished in, and the value it reported last.
#[derive(Clone, Copy, Debug, PartialEq, ZeroCopySend)]
#[type_name("BlocksAndValuesOfOneNameBoardEntry")]
#[repr(C)]
pub struct BlocksAndValuesOfOneNameBoardEntry {
    /// The name in UTF-8, zero from its end on; all zero until written.
    name: [u8; BYTES_ONE_NAME_A_NODE_GIVES_HOLDS],
    pub values_reported: u64,
    last_value: f64,
    latest_second: BlocksOfOneNameInOneSecond,
    second_before: BlocksOfOneNameInOneSecond,
}

impl Default for BlocksAndValuesOfOneNameBoardEntry {
    fn default() -> Self {
        Self {
            name: [0; BYTES_ONE_NAME_A_NODE_GIVES_HOLDS],
            values_reported: 0,
            last_value: 0.0,
            latest_second: BlocksOfOneNameInOneSecond::default(),
            second_before: BlocksOfOneNameInOneSecond::default(),
        }
    }
}

impl BlocksAndValuesOfOneNameBoardEntry {
    /// Whether [`Self::named`] holds the whole of `name`: 1 to
    /// [`BYTES_ONE_NAME_A_NODE_GIVES_HOLDS`] bytes of UTF-8 with no zero byte.
    pub fn holds_the_name(name: &str) -> bool {
        !name.is_empty() && name.len() <= BYTES_ONE_NAME_A_NODE_GIVES_HOLDS && !name.contains('\0')
    }

    /// The entry of as much of `name` as fits, before any block or value goes by it.
    pub fn named(name: &str) -> Self {
        let mut entry = Self::default();
        let fits = name.floor_char_boundary(BYTES_ONE_NAME_A_NODE_GIVES_HOLDS);
        entry.name[..fits].copy_from_slice(&name.as_bytes()[..fits]);
        entry
    }

    /// Whether the name was written.
    pub fn has_a_name(&self) -> bool {
        self.name[0] != 0
    }

    /// The name; `None` until it was written.
    pub fn name_written(&self) -> Option<String> {
        self.has_a_name()
            .then(|| text_of_a_zero_padded_name(&self.name))
    }

    /// Count a block that finished at `finished_at_monotonic_ns`, `own_ns` of its `elapsed_ns` spent
    /// in no other block.
    pub fn count_a_block(&mut self, finished_at_monotonic_ns: u64, elapsed_ns: u64, own_ns: u64) {
        let second = finished_at_monotonic_ns / NANOSECONDS_IN_A_SECOND;
        if self.latest_second.blocks == 0 || self.latest_second.second < second {
            self.second_before = std::mem::replace(
                &mut self.latest_second,
                BlocksOfOneNameInOneSecond::numbered(second),
            );
        }
        // One thread may count a block after another counted one that finished later.
        if self.second_before.second < second && second < self.latest_second.second {
            self.second_before = BlocksOfOneNameInOneSecond::numbered(second);
        }
        if let Some(of_its_second) = [&mut self.latest_second, &mut self.second_before]
            .into_iter()
            .find(|held| held.second == second)
        {
            of_its_second.count(elapsed_ns, own_ns);
        }
    }

    /// This without the blocks that finished from `second_end_monotonic_ns` on, a whole second of the
    /// machine's monotonic clock, so that a second not over yet is never read as a whole one.
    pub fn until_the_second_that_ended_at(&self, second_end_monotonic_ns: u64) -> Self {
        let running = second_end_monotonic_ns / NANOSECONDS_IN_A_SECOND;
        let mut ended = *self;
        if ended.latest_second.blocks > 0 && ended.latest_second.second >= running {
            ended.latest_second = std::mem::take(&mut ended.second_before);
        }
        ended
    }

    /// Note that the node reported `value`.
    pub fn note_a_value(&mut self, value: f64) {
        self.values_reported += 1;
        self.last_value = value;
    }

    /// The value reported last; `None` where none was.
    pub fn last_value(&self) -> Option<f64> {
        (self.values_reported > 0).then_some(self.last_value)
    }

    /// Whether a block ever finished under the name.
    pub fn a_block_finished(&self) -> bool {
        self.latest_second.blocks > 0
    }

    /// The blocks that finished in the second that ended at `second_end_monotonic_ns`, a whole
    /// second of the machine's monotonic clock; `None` where none did, or blocks finished in two
    /// later seconds since.
    pub fn in_the_second_that_ended_at(
        &self,
        second_end_monotonic_ns: u64,
    ) -> Option<&BlocksOfOneNameInOneSecond> {
        let second = (second_end_monotonic_ns / NANOSECONDS_IN_A_SECOND).checked_sub(1)?;
        [&self.latest_second, &self.second_before]
            .into_iter()
            .find(|held| held.blocks > 0 && held.second == second)
    }
}

#[cfg(test)]
mod tests;
