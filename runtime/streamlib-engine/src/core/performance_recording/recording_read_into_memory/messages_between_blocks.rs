// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which block of a recording sent each message, and which read it.

use std::collections::BTreeSet;

use streamlib_runtime_client_contract::local_api_wire_contract::KindOfARecordedRow;

use super::{BlockInMemory, RecordingInMemory};

/// The blocks that sent and read the messages of a recording. Each takes 16 bytes of memory for an
/// end of a message, which takes 10 of its file and more for the block.
#[derive(Debug, Default)]
pub(in crate::core::performance_recording) struct MessagesBetweenBlocks(
    EndsOfAMessage<Vec<EndOfAMessage>>,
);

/// What holds of the end a message was sent at, and of the one it was read at.
#[derive(Debug, Default)]
pub(super) struct EndsOfAMessage<Held> {
    pub(super) sent: Held,
    pub(super) read: Held,
}

/// Which end of a message a block is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::core::performance_recording) enum EndOfAMessageABlockIsAt {
    Sent,
    Read,
}

/// One block of a recording: its row, and its place among that row's, those of each depth after
/// those of the one before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::core::performance_recording) struct BlockByItsPlace {
    pub(in crate::core::performance_recording) row: u32,
    pub(super) place: u32,
}

#[derive(Debug, Clone, Copy)]
struct EndOfAMessage {
    /// What the message is known by on its link.
    message: u64,
    block: BlockByItsPlace,
}

impl<Held> EndsOfAMessage<Held> {
    fn at(&self, end: EndOfAMessageABlockIsAt) -> &Held {
        match end {
            EndOfAMessageABlockIsAt::Sent => &self.sent,
            EndOfAMessageABlockIsAt::Read => &self.read,
        }
    }
}

impl MessagesBetweenBlocks {
    /// Keep the `messages` that `block` sent and read, whose place is, until
    /// [`Self::sort_with`], among its row's as they were written.
    pub(super) fn keep(&mut self, messages: EndsOfAMessage<Vec<u64>>, block: BlockByItsPlace) {
        for (kept, messages) in [
            (&mut self.0.sent, messages.sent),
            (&mut self.0.read, messages.read),
        ] {
            kept.extend(
                messages
                    .into_iter()
                    .map(|message| EndOfAMessage { message, block }),
            );
        }
    }

    /// Put each block at its place in `place_of_each_written`, by its row and the place it was
    /// written at, and sort the messages.
    pub(super) fn sort_with(&mut self, place_of_each_written: &[Vec<u32>]) {
        for ends in [&mut self.0.sent, &mut self.0.read] {
            // A file cut short may have the messages of a block it does not hold.
            ends.retain_mut(|end| {
                let places = &place_of_each_written[end.block.row as usize];
                places
                    .get(end.block.place as usize)
                    .map(|place| end.block.place = *place)
                    .is_some()
            });
            ends.sort_unstable_by_key(|end| (end.message, end.block));
            ends.dedup_by_key(|end| (end.message, end.block));
            ends.shrink_to_fit();
        }
    }

    /// The block at the other end of each message `blocks` are at the end `at` of, one for each
    /// message, by row and place.
    pub(in crate::core::performance_recording) fn at_the_other_end(
        &self,
        blocks: &[BlockByItsPlace],
        at: EndOfAMessageABlockIsAt,
    ) -> Vec<BlockByItsPlace> {
        let others = self.0.at(match at {
            EndOfAMessageABlockIsAt::Sent => EndOfAMessageABlockIsAt::Read,
            EndOfAMessageABlockIsAt::Read => EndOfAMessageABlockIsAt::Sent,
        });
        let mut at_the_other_end: Vec<_> = self
            .0
            .at(at)
            .iter()
            .filter(|end| blocks.contains(&end.block))
            .flat_map(|end| {
                let first = others.partition_point(|other| other.message < end.message);
                others[first..]
                    .iter()
                    .take_while(|other| other.message == end.message)
                    .map(|other| other.block)
            })
            .collect();
        at_the_other_end.sort_unstable();
        at_the_other_end
    }
}

impl RecordingInMemory {
    /// The row of each node that sent a message, with that of each node that read one of them, in
    /// its runs or outside of them.
    pub(in crate::core::performance_recording) fn which_node_sent_to_which(
        &self,
    ) -> BTreeSet<(u32, u32)> {
        // A node's request to the engine is an arrow too, between rows that hold no message.
        let node_of_each_row: Vec<_> = (0..)
            .zip(&self.rows)
            .map(|(row, held)| {
                matches!(
                    held.kind,
                    KindOfARecordedRow::Node | KindOfARecordedRow::Messages
                )
                .then(|| self.row_of_the_node_of(row))
                .flatten()
            })
            .collect();
        let nodes_at = |ends: &[EndOfAMessage]| -> Vec<u32> {
            ends.chunk_by(|one, next| one.block.row == next.block.row)
                .filter_map(|of_one_row| node_of_each_row[of_one_row[0].block.row as usize])
                .collect()
        };
        let mut sent_to = BTreeSet::new();
        let mut read = self.messages.0.read.as_slice();
        for sent in self
            .messages
            .0
            .sent
            .chunk_by(|one, next| one.message == next.message)
        {
            let message = sent[0].message;
            let before = read.iter().take_while(|end| end.message < message);
            read = &read[before.count()..];
            let of_it = read.iter().take_while(|end| end.message == message);
            let (of_it, after_it) = read.split_at(of_it.count());
            read = after_it;
            let readers = nodes_at(of_it);
            for sender in nodes_at(sent) {
                sent_to.extend(readers.iter().map(|reader| (sender, *reader)));
            }
        }
        sent_to
    }

    /// The `index`th block of `row` inside of `depth` others.
    pub(in crate::core::performance_recording) fn place_of(
        &self,
        row: u32,
        depth: usize,
        index: usize,
    ) -> BlockByItsPlace {
        let before: usize = self.rows[row as usize].blocks_by_depth[..depth]
            .iter()
            .map(Vec::len)
            .sum();
        BlockByItsPlace {
            row,
            place: (before + index) as u32,
        }
    }

    /// The block at `place`, and how many blocks of its row it is inside of.
    pub(in crate::core::performance_recording) fn block_at(
        &self,
        place: BlockByItsPlace,
    ) -> Option<(&BlockInMemory, u32)> {
        let mut index = place.place as usize;
        for (of_one_depth, depth) in self.rows[place.row as usize]
            .blocks_by_depth
            .iter()
            .zip(0..)
        {
            if let Some(block) = of_one_depth.get(index) {
                return Some((block, depth));
            }
            index -= of_one_depth.len();
        }
        None
    }
}
