// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks of a saved recording whose name holds some words, found one at a time.

use streamlib_runtime_client_contract::local_api_wire_contract::{
    BlockFoundInARecording, FindRecordedBlockToolResult,
};

use super::SavedPerformanceRecordings;
use super::recording_read_into_memory::{BlockInMemory, RecordingInMemory};
use crate::core::{Error, Result};

/// Which of the blocks whose name holds some words is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhichBlockFound {
    /// The one of this number, the first being 1.
    OfTheNumber(u32),
    /// The first that began then or later, else the first of all.
    FromTheMoment(u64),
}

impl SavedPerformanceRecordings {
    /// How many blocks of the recording `recording_id` have a name that holds `words`, whichever
    /// case its letters are in, and `which` of them, by when they began. Refused for no words, for a
    /// number past them, and for a recording [`Self::stretch_of`] refuses.
    pub fn block_named_in(
        &self,
        recording_id: &str,
        words: &str,
        which: WhichBlockFound,
    ) -> Result<FindRecordedBlockToolResult> {
        block_named(&*self.recording_in_memory(recording_id)?, words, which)
    }
}

struct Found<'a> {
    block: &'a BlockInMemory,
    row: u32,
    depth: u32,
    /// Its place among those of its row and depth, which several of one moment are told apart by.
    index: usize,
}

impl Found<'_> {
    fn in_order(&self) -> (u64, u32, u32, usize) {
        (self.block.began_after_ns, self.row, self.depth, self.index)
    }
}

fn block_named(
    recording: &RecordingInMemory,
    words: &str,
    which: WhichBlockFound,
) -> Result<FindRecordedBlockToolResult> {
    let words = words.trim().to_lowercase();
    if words.is_empty() {
        return Err(Error::Configuration(
            "`words` is empty; say some of the name of a block".into(),
        ));
    }
    let holds_them: Vec<bool> = recording
        .names
        .iter()
        .map(|name| name.to_lowercase().contains(&words))
        .collect();
    let mut found: Vec<Found<'_>> = (0..)
        .zip(&recording.rows)
        .flat_map(|(row, on_row)| {
            (0..)
                .zip(&on_row.blocks_by_depth)
                .flat_map(move |(depth, blocks)| {
                    (0..).zip(blocks).map(move |(index, block)| Found {
                        block,
                        row,
                        depth,
                        index,
                    })
                })
        })
        .filter(|found| holds_them[found.block.name as usize])
        .collect();
    let block_count = found.len() as u32;
    if found.is_empty() {
        return Ok(FindRecordedBlockToolResult {
            block_count,
            block: None,
        });
    }
    let index = match which {
        WhichBlockFound::OfTheNumber(number) if (1..=block_count).contains(&number) => {
            number as usize - 1
        }
        WhichBlockFound::OfTheNumber(number) => {
            return Err(Error::Configuration(format!(
                "`number` is {number}, and {block_count} blocks have those words in their name, \
                 numbered from 1"
            )));
        }
        WhichBlockFound::FromTheMoment(at_ns) => {
            let before = found
                .iter()
                .filter(|found| found.block.began_after_ns < at_ns)
                .count();
            if before == found.len() { 0 } else { before }
        }
    };
    let (
        _,
        Found {
            block, row, depth, ..
        },
        _,
    ) = found.select_nth_unstable_by_key(index, Found::in_order);
    Ok(FindRecordedBlockToolResult {
        block_count,
        block: Some(BlockFoundInARecording {
            number: index as u32 + 1,
            row: *row,
            kind: recording.rows[*row as usize].kind,
            depth: *depth,
            name: recording.names[block.name as usize].clone(),
            node: recording.name_of_the_node_of(*row),
            began_after_ns: block.began_after_ns,
            lasted_ns: block.lasted_ns,
        }),
    })
}

#[cfg(test)]
mod tests;
