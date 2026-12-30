// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the time of a saved recording went to: each node's runs, its steps inside of them, its passes
//! on the graphics card, its waits and shader compiles, each kind of block together.

use std::cmp::Reverse;
use std::collections::HashMap;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    KindOfARecordedRow, TotalOfRecordedBlocks, TotalRecordedBlocksToolResult,
};

use super::SavedPerformanceRecordings;
use super::one_block_of_a_saved_recording::median_of;
use super::questions_of_a_saved_recording::how_many_rows_to_answer;
use super::recording_read_into_memory::{BlockInMemory, RecordingInMemory};
use super::stretch_of_a_saved_recording::PartOfARecording;
use crate::core::Result;

impl SavedPerformanceRecordings {
    /// The blocks that ran on the part `from_ns` to `to_ns` of the recording `recording_id`, all of
    /// it for `None`, those of one name inside of the same others together, the `at_most` that
    /// took the longest in all first.
    pub fn totals_of_blocks(
        &self,
        recording_id: &str,
        from_ns: Option<u64>,
        to_ns: Option<u64>,
        at_most: Option<u32>,
    ) -> Result<TotalRecordedBlocksToolResult> {
        let at_most = how_many_rows_to_answer(at_most)?;
        let recording = self.recording_in_memory(recording_id)?;
        let part = PartOfARecording::of(&recording, from_ns, to_ns)?;
        Ok(totals_in(&recording, part, at_most))
    }
}

/// The blocks of one name on one row, inside of the same others.
struct BlocksTogether {
    row: u32,
    name: u32,
    inside_of: Option<usize>,
    /// How long each took, whole.
    times: Vec<u64>,
    lasted_ns_in_the_part: u64,
    /// How much of that those inside of them did.
    lasted_ns_of_those_inside: u64,
}

/// The blocks of one depth of a row, in the order they began, and among which each is.
#[derive(Default)]
struct BlocksOfOneDepth<'a> {
    blocks: &'a [BlockInMemory],
    among: Vec<Option<usize>>,
}

impl BlocksOfOneDepth<'_> {
    /// Those among which the block is that `block` began in, and ended in too.
    fn around(&self, block: &BlockInMemory) -> Option<usize> {
        let began_no_later = self
            .blocks
            .partition_point(|other| other.began_after_ns <= block.began_after_ns);
        let place = began_no_later.checked_sub(1)?;
        (self.blocks[place].ended_after_ns() >= block.ended_after_ns())
            .then_some(self.among[place])?
    }
}

/// The blocks of a recording taken together by what they are.
struct TakenTogether<'a> {
    recording: &'a RecordingInMemory,
    part: PartOfARecording,
    together: Vec<BlocksTogether>,
    of_each: HashMap<(u32, Option<usize>, &'a str), usize>,
}

impl<'a> TakenTogether<'a> {
    fn take(&mut self, row: u32, inside_of: Option<usize>, block: &BlockInMemory) -> Option<usize> {
        if !self.part.holds_some_of(block) {
            return None;
        }
        let name = &*self.recording.names[block.name as usize];
        let its = *self
            .of_each
            .entry((row, inside_of, name))
            .or_insert_with(|| {
                self.together.push(BlocksTogether {
                    row,
                    name: block.name,
                    inside_of,
                    times: Vec::new(),
                    lasted_ns_in_the_part: 0,
                    lasted_ns_of_those_inside: 0,
                });
                self.together.len() - 1
            });
        let lasted_in_the_part = self.part.how_much_it_holds_of(block);
        self.together[its].times.push(block.lasted_ns);
        self.together[its].lasted_ns_in_the_part += lasted_in_the_part;
        if let Some(around) = inside_of {
            self.together[around].lasted_ns_of_those_inside += lasted_in_the_part;
        }
        Some(its)
    }

    /// Take every block of `row`, the outermost being inside of those `outermost_are_inside_of`
    /// holds; answers the outermost.
    fn take_a_row(
        &mut self,
        row: u32,
        outermost_are_inside_of: &BlocksOfOneDepth<'a>,
    ) -> BlocksOfOneDepth<'a> {
        let mut outermost = BlocksOfOneDepth::default();
        let mut around = BlocksOfOneDepth::default();
        let recording = self.recording;
        for (depth, blocks) in recording.rows[row as usize]
            .blocks_by_depth
            .iter()
            .enumerate()
        {
            let is_outermost = depth == 0;
            let among = blocks
                .iter()
                .map(|block| {
                    let around = if is_outermost {
                        outermost_are_inside_of
                    } else {
                        &around
                    };
                    self.take(row, around.around(block), block)
                })
                .collect();
            let of_this_depth = BlocksOfOneDepth { blocks, among };
            if is_outermost {
                outermost = BlocksOfOneDepth {
                    blocks,
                    among: of_this_depth.among.clone(),
                };
            }
            around = of_this_depth;
        }
        outermost
    }
}

fn totals_in(
    recording: &RecordingInMemory,
    part: PartOfARecording,
    at_most: usize,
) -> TotalRecordedBlocksToolResult {
    let mut taken = TakenTogether {
        recording,
        part,
        together: Vec::new(),
        of_each: HashMap::new(),
    };
    let nothing = BlocksOfOneDepth::default();
    let mut runs_of_each_node = HashMap::new();
    for (row, held) in (0..).zip(&recording.rows) {
        match held.kind {
            KindOfARecordedRow::Node => {
                let runs = taken.take_a_row(row, &nothing);
                runs_of_each_node.insert(row, runs);
            }
            // A node's steps are inside of its runs, on whichever thread they were.
            KindOfARecordedRow::Blocks => {
                let runs = recording
                    .row_of_the_node_of(row)
                    .and_then(|node| runs_of_each_node.get(&node));
                taken.take_a_row(row, runs.unwrap_or(&nothing));
            }
            KindOfARecordedRow::GraphicsPasses
            | KindOfARecordedRow::ComputePasses
            | KindOfARecordedRow::TransferPasses
            | KindOfARecordedRow::ShaderCompiles
            | KindOfARecordedRow::Waits => {
                taken.take_a_row(row, &nothing);
            }
            _ => {}
        }
    }
    answered(recording, taken.together, at_most)
}

/// The `at_most` of `together` that took the longest in all.
fn answered(
    recording: &RecordingInMemory,
    mut together: Vec<BlocksTogether>,
    at_most: usize,
) -> TotalRecordedBlocksToolResult {
    // Those around others took at least as long and were met before them, so they come before them.
    let mut order: Vec<_> = (0..together.len()).collect();
    order.sort_by_key(|its| Reverse(together[*its].lasted_ns_in_the_part));
    let more = order.len() > at_most;
    order.truncate(at_most);
    let place_of_each: HashMap<_, _> = order.iter().copied().zip(0..).collect();
    let totals = order
        .into_iter()
        .map(|its| {
            let blocks = &mut together[its];
            TotalOfRecordedBlocks {
                name: recording.names[blocks.name as usize].clone(),
                kind: recording.rows[blocks.row as usize].kind,
                row: blocks.row,
                node: recording.name_of_the_node_of(blocks.row),
                inside_of: blocks
                    .inside_of
                    .and_then(|around| place_of_each.get(&around).copied()),
                block_count: blocks.times.len() as u32,
                lasted_ns_in_all: blocks.lasted_ns_in_the_part,
                lasted_ns_outside_of_those_inside: blocks
                    .lasted_ns_in_the_part
                    .saturating_sub(blocks.lasted_ns_of_those_inside),
                median_lasted_ns: median_of(&mut blocks.times),
                longest_lasted_ns: blocks.times.iter().copied().max().unwrap_or(0),
            }
        })
        .collect();
    TotalRecordedBlocksToolResult { totals, more }
}

#[cfg(test)]
mod tests;
