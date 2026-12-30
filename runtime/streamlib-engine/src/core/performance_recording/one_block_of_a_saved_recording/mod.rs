// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One block of a saved recording: its facts, every other of its name, and what ran while it did.

use std::cmp::Reverse;
use std::ops::RangeInclusive;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    KindOfARecordedRow, RanAtTheSameTime, WhatARecordedTickCountsOnTheWire,
};

use super::SavedPerformanceRecordings;
use super::pictures_of_a_saved_recording::{TickOfAnEpoch, when_a_tick_began};
use super::recording_read_into_memory::{
    BlockInMemory, RecordingInMemory, RowInMemory, WHAT_TICKS_COUNT,
};
use super::stretch_of_a_saved_recording::{AppendsOneFactOfEach, MOST_ANSWERED};
use crate::core::{Error, Result};

/// Which block of a recording is asked for: the longest that began within a time.
#[derive(Debug, Clone)]
pub struct BlockOfARecordingAskedFor {
    /// The index of the block's row.
    pub row: u32,
    /// How many blocks of its row it is inside of.
    pub depth: u32,
    /// When it began, after the recording did.
    pub began_after_ns: RangeInclusive<u64>,
}

/// One block of a recording, as `ReadRecordedBlockToolResult` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockOfARecording {
    /// Its name.
    pub name: String,
    /// When it began, after the recording did.
    pub began_after_ns: u64,
    /// How long it took.
    pub lasted_ns: u64,
    /// The tick it was on.
    pub tick: Option<i64>,
    /// What `tick` counts.
    pub tick_counts: Option<WhatARecordedTickCountsOnTheWire>,
    /// How many times the project's beat had changed by it.
    pub beat_epoch: u32,
    /// How long after the first run on its tick it began.
    pub began_after_its_tick_ns: Option<u64>,
    /// The processor time its thread spent in it.
    pub processor_time_ns: Option<u64>,
    /// The time half of the blocks of its name took no longer than.
    pub median_lasted_ns: u64,
    /// How many blocks `of_its_name` holds.
    pub of_its_name_count: u32,
    /// Every block of its name on its row.
    pub of_its_name: Vec<u8>,
    /// What ran while it did.
    pub running_at_the_same_time: Vec<RanAtTheSameTime>,
}

impl SavedPerformanceRecordings {
    /// The block `asked_for` of the recording `recording_id`. Refused when no block began then,
    /// for a row or depth the recording has not, and for a recording [`Self::stretch_of`] refuses.
    pub fn block_of(
        &self,
        recording_id: &str,
        asked_for: BlockOfARecordingAskedFor,
    ) -> Result<BlockOfARecording> {
        block_in(&*self.recording_in_memory(recording_id)?, asked_for)
    }
}

fn block_in(
    recording: &RecordingInMemory,
    asked_for: BlockOfARecordingAskedFor,
) -> Result<BlockOfARecording> {
    let BlockOfARecordingAskedFor {
        row,
        depth,
        began_after_ns,
    } = asked_for;
    let on_row = recording.rows.get(row as usize).ok_or_else(|| {
        Error::Configuration(format!(
            "row {row} is past the recording's {} rows",
            recording.rows.len()
        ))
    })?;
    let of_its_depth = on_row
        .blocks_by_depth
        .get(depth as usize)
        .map_or(&[][..], Vec::as_slice);
    let first =
        of_its_depth.partition_point(|block| block.began_after_ns < *began_after_ns.start());
    let block = of_its_depth[first..]
        .iter()
        .take_while(|block| block.began_after_ns <= *began_after_ns.end())
        // The first of those that lasted the longest.
        .min_by_key(|block| Reverse(block.lasted_ns))
        .ok_or_else(|| {
            Error::Configuration(format!(
                "no block of row {row} inside of {depth} others began from {} to {} ns after the \
                 recording did",
                began_after_ns.start(),
                began_after_ns.end()
            ))
        })?;
    let of_its_name = blocks_named_as(block, on_row, recording);
    if of_its_name.len() > MOST_ANSWERED {
        return Err(Error::Configuration(format!(
            "row {row} holds more than {MOST_ANSWERED} blocks of that name; ask \
             `read_recording_stretch` for a stretch of them"
        )));
    }
    Ok(BlockOfARecording {
        name: recording.names[block.name as usize].clone(),
        began_after_ns: block.began_after_ns,
        lasted_ns: block.lasted_ns,
        tick: block.tick(),
        tick_counts: WHAT_TICKS_COUNT
            .into_iter()
            .find(|counts| counts.number_in_a_stretch() == block.tick_counts),
        beat_epoch: block.beat_epoch,
        began_after_its_tick_ns: TickOfAnEpoch::of(block)
            .and_then(|tick| when_a_tick_began(recording, tick))
            .and_then(|tick_began| block.began_after_ns.checked_sub(tick_began)),
        processor_time_ns: block.processor_time.ns(),
        median_lasted_ns: median_time_of(&of_its_name),
        of_its_name_count: of_its_name.len() as u32,
        of_its_name: bytes_of_the_blocks_of_a_name(&of_its_name),
        running_at_the_same_time: what_ran_during(block, row, recording),
    })
}

/// A block, and how many blocks of its row it is inside of.
type BlockAndItsDepth<'a> = (&'a BlockInMemory, u16);

/// Every block of `on_row` with the name of `block`, itself too, by when it began.
fn blocks_named_as<'a>(
    block: &BlockInMemory,
    on_row: &'a RowInMemory,
    recording: &RecordingInMemory,
) -> Vec<BlockAndItsDepth<'a>> {
    let its_name = &recording.names[block.name as usize];
    let mut named: Vec<_> = on_row
        .blocks_by_depth
        .iter()
        .zip(0..)
        .flat_map(|(of_one_depth, depth)| of_one_depth.iter().map(move |block| (block, depth)))
        // Most share the number of their name; one named in the event itself has one of its own.
        .filter(|(other, _)| {
            other.name == block.name || recording.names[other.name as usize] == *its_name
        })
        .collect();
    named.sort_by_key(|(block, _)| block.began_after_ns);
    named
}

fn median_time_of(blocks: &[BlockAndItsDepth<'_>]) -> u64 {
    let mut times: Vec<_> = blocks.iter().map(|(block, _)| block.lasted_ns).collect();
    let middle = times.len().saturating_sub(1) / 2;
    times.select_nth_unstable(middle).1.to_owned()
}

/// The rows of `recording` with blocks that ran while `block`, of `its_row`, did: every node's
/// passes and shader compiles, and the runs of each other node.
fn what_ran_during(
    block: &BlockInMemory,
    its_row: u32,
    recording: &RecordingInMemory,
) -> Vec<RanAtTheSameTime> {
    let its_node = node_of(its_row, recording);
    let mut ran: Vec<_> = (0..)
        .zip(&recording.rows)
        .filter(|(row, on_row)| match on_row.kind {
            KindOfARecordedRow::Node => Some(*row) != its_node,
            KindOfARecordedRow::GraphicsPasses
            | KindOfARecordedRow::ComputePasses
            | KindOfARecordedRow::TransferPasses
            | KindOfARecordedRow::ShaderCompiles => *row != its_row,
            _ => false,
        })
        .filter_map(|(row, on_row)| what_ran_of_a_row_during(block, row, on_row, recording))
        .collect();
    ran.sort_by_key(|ran| (Reverse(ran.overlap_ns), ran.row));
    ran
}

/// The node `row` is of, itself when it is a node's.
fn node_of(row: u32, recording: &RecordingInMemory) -> Option<u32> {
    std::iter::successors(Some(row), |row| recording.rows[*row as usize].under)
        .find(|row| recording.rows[*row as usize].kind == KindOfARecordedRow::Node)
}

fn what_ran_of_a_row_during(
    block: &BlockInMemory,
    row: u32,
    on_row: &RowInMemory,
    recording: &RecordingInMemory,
) -> Option<RanAtTheSameTime> {
    let outermost = on_row.blocks_by_depth.first()?;
    let overlap_with = |other: &BlockInMemory| {
        other
            .ended_after_ns()
            .min(block.ended_after_ns())
            .saturating_sub(other.began_after_ns.max(block.began_after_ns))
    };
    let first = outermost.partition_point(|other| other.ended_after_ns() <= block.began_after_ns);
    let during = || {
        outermost[first..]
            .iter()
            .take_while(|other| other.began_after_ns < block.ended_after_ns())
            .filter(|other| overlap_with(other) > 0)
    };
    let for_the_longest = during().min_by_key(|other| Reverse(overlap_with(other)))?;
    Some(RanAtTheSameTime {
        row,
        overlap_ns: during().map(overlap_with).sum(),
        block_count: during().count() as u32,
        name: recording.names[for_the_longest.name as usize].clone(),
        began_after_ns: for_the_longest.began_after_ns,
        lasted_ns: for_the_longest.lasted_ns,
    })
}

fn bytes_of_the_blocks_of_a_name(blocks: &[BlockAndItsDepth<'_>]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut append = AppendsOneFactOfEach {
        of: blocks,
        to: &mut bytes,
    };
    append.fact(|(block, _)| (block.began_after_ns as f64).to_le_bytes());
    append.fact(|(block, _)| (block.lasted_ns as f64).to_le_bytes());
    append.fact(|(block, _)| {
        block
            .tick()
            .map_or(f64::NAN, |tick| tick as f64)
            .to_le_bytes()
    });
    append.fact(|(block, _)| block.beat_epoch.to_le_bytes());
    append.fact(|(_, depth)| depth.to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests;
