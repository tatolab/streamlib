// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One block of a saved recording: its facts, every other of its name, and what ran while it did.

use std::cmp::Reverse;
use std::ops::RangeInclusive;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    BlockAtTheOtherEndOfMessages, KindOfARecordedRow, MARK_OF_A_POINT, RanAtTheSameTime,
    WhatARecordedTickCountsOnTheWire, WorkOfAGraphicsPass,
};

use super::SavedPerformanceRecordings;
use super::pictures_of_a_saved_recording::{TickOfAnEpoch, when_a_tick_began};
use super::recording_read_into_memory::messages_between_blocks::{
    BlockByItsPlace, EndOfAMessageABlockIsAt,
};
use super::recording_read_into_memory::{
    BlockInMemory, RecordingInMemory, RowInMemory, WHAT_TICKS_COUNT,
};
use super::stretch_of_a_saved_recording::{AppendsOneFactOfEach, MOST_ANSWERED, PartOfARecording};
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
    /// The processor core its thread was on as it began, for a run of a node.
    pub core_it_began_on: Option<u32>,
    /// The core its thread was on as it ended.
    pub core_it_ended_on: Option<u32>,
    /// What the graphics card did in it.
    pub graphics_work: Option<WorkOfAGraphicsPass>,
    /// The time half of the blocks of its name took no longer than.
    pub median_lasted_ns: u64,
    /// How many blocks `of_its_name` holds.
    pub of_its_name_count: u32,
    /// Every block of its name on its row.
    pub of_its_name: Vec<u8>,
    /// What ran while it did.
    pub running_at_the_same_time: Vec<RanAtTheSameTime>,
    /// What sent the messages it read.
    pub read_messages_of: Vec<BlockAtTheOtherEndOfMessages>,
    /// What read the messages it sent.
    pub sent_messages_to: Vec<BlockAtTheOtherEndOfMessages>,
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
    let (index, block) = (first..)
        .zip(&of_its_depth[first..])
        .take_while(|(_, block)| block.began_after_ns <= *began_after_ns.end())
        // The first of those that lasted the longest.
        .min_by_key(|(_, block)| Reverse(block.lasted_ns))
        .ok_or_else(|| {
            Error::Configuration(format!(
                "no block of row {row} inside of {depth} others began from {} to {} ns after the \
                 recording did",
                began_after_ns.start(),
                began_after_ns.end()
            ))
        })?;
    let of_its_name = blocks_named_as(block, on_row, recording);
    let cores = recording.cores_of(block);
    if of_its_name.len() > MOST_ANSWERED {
        return Err(Error::Configuration(format!(
            "row {row} holds more than {MOST_ANSWERED} blocks of that name; ask \
             `read_recording_stretch` for a stretch of them"
        )));
    }
    // A message sent outside a run on several links at once is a point for each.
    let its_places: Vec<_> = (index..)
        .zip(&of_its_depth[index..])
        .take_while(|(at, other)| {
            *at == index
                || other.marks & MARK_OF_A_POINT != 0
                    && (other.began_after_ns, other.name) == (block.began_after_ns, block.name)
        })
        .map(|(at, _)| recording.place_of(row, depth as usize, at))
        .collect();
    Ok(BlockOfARecording {
        name: recording.names[block.name as usize].clone(),
        began_after_ns: block.began_after_ns,
        lasted_ns: block.lasted_ns,
        tick: block.tick(),
        tick_counts: what_a_tick_counts(block.tick_counts),
        beat_epoch: block.beat_epoch,
        began_after_its_tick_ns: TickOfAnEpoch::of(block)
            .and_then(|tick| when_a_tick_began(recording, tick))
            .and_then(|tick_began| block.began_after_ns.checked_sub(tick_began)),
        processor_time_ns: block.processor_time.ns(),
        core_it_began_on: cores.it_began_on.map(u32::from),
        core_it_ended_on: cores.it_ended_on.map(u32::from),
        graphics_work: recording.work_of(recording.place_of(row, depth as usize, index)),
        median_lasted_ns: median_of(
            &mut of_its_name
                .iter()
                .map(|(block, _)| block.lasted_ns)
                .collect::<Vec<_>>(),
        ),
        of_its_name_count: of_its_name.len() as u32,
        of_its_name: bytes_of_the_blocks_of_a_name(&of_its_name),
        running_at_the_same_time: what_ran_during(block, row, recording),
        read_messages_of: at_the_other_end_of_its_messages(
            &its_places,
            EndOfAMessageABlockIsAt::Read,
            recording,
        ),
        sent_messages_to: at_the_other_end_of_its_messages(
            &its_places,
            EndOfAMessageABlockIsAt::Sent,
            recording,
        ),
    })
}

/// The blocks at the other end of the messages those at `places` are at the end `at` of, by when they
/// began.
fn at_the_other_end_of_its_messages(
    places: &[BlockByItsPlace],
    at: EndOfAMessageABlockIsAt,
    recording: &RecordingInMemory,
) -> Vec<BlockAtTheOtherEndOfMessages> {
    let mut others: Vec<_> = recording
        .messages
        .at_the_other_end(places, at)
        .chunk_by(|one, next| one == next)
        .filter_map(|of_one_block| {
            let (block, depth) = recording.block_at(of_one_block[0])?;
            Some(BlockAtTheOtherEndOfMessages {
                row: of_one_block[0].row,
                depth,
                name: recording.names[block.name as usize].clone(),
                began_after_ns: block.began_after_ns,
                lasted_ns: block.lasted_ns,
                message_count: of_one_block.len() as u32,
            })
        })
        .collect();
    others.sort_by_key(|other| (other.began_after_ns, other.row));
    others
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

/// What a tick a stretch's blocks number `number` counts.
pub(super) fn what_a_tick_counts(number: u8) -> Option<WhatARecordedTickCountsOnTheWire> {
    WHAT_TICKS_COUNT
        .into_iter()
        .find(|counts| counts.number_in_a_stretch() == number)
}

/// The time half of `times` are no longer than, which are put in another order; 0 for none.
pub(super) fn median_of(times: &mut [u64]) -> u64 {
    the_time_this_many_in_a_hundred_are_within(times, 50)
}

/// The shortest of `times` that `hundredths` in 100 of them are no longer than, which are put in
/// another order; 0 for none.
pub(super) fn the_time_this_many_in_a_hundred_are_within(
    times: &mut [u64],
    hundredths: usize,
) -> u64 {
    let Some(place) = (times.len() * hundredths).div_ceil(100).checked_sub(1) else {
        return 0;
    };
    *times.select_nth_unstable(place).1
}

/// The rows of `recording` with blocks that ran while `block`, of `its_row`, did: every node's
/// passes and shader compiles, and the runs of each other node.
fn what_ran_during(
    block: &BlockInMemory,
    its_row: u32,
    recording: &RecordingInMemory,
) -> Vec<RanAtTheSameTime> {
    let its_node = recording.row_of_the_node_of(its_row);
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

fn what_ran_of_a_row_during(
    block: &BlockInMemory,
    row: u32,
    on_row: &RowInMemory,
    recording: &RecordingInMemory,
) -> Option<RanAtTheSameTime> {
    let outermost = on_row.blocks_by_depth.first()?;
    let its_time = PartOfARecording::during(block);
    let overlap_with = |other: &BlockInMemory| its_time.how_much_it_holds_of(other);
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
