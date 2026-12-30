// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a node of a saved recording finished each picture, and when each tick of the project's beat
//! began.

use std::collections::BTreeMap;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    KindOfARecordedRow, WhatARecordedTickCountsOnTheWire,
};

use super::SavedPerformanceRecordings;
use super::recording_read_into_memory::{BlockInMemory, RecordingInMemory, RowInMemory};
use super::stretch_of_a_saved_recording::AppendsOneFactOfEach;
use crate::core::{Error, Result};

/// When a node finished each picture, and the ticks of the project's beat. They are laid out as
/// `ReadRecordingPicturesToolResult` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PicturesOfARecording {
    /// The index of the node's row; `None` when no node ran.
    pub row: Option<u32>,
    /// How many pictures `pictures` holds.
    pub picture_count: u32,
    /// The pictures.
    pub pictures: Vec<u8>,
    /// How many ticks `ticks` holds.
    pub tick_count: u32,
    /// The ticks.
    pub ticks: Vec<u8>,
}

impl SavedPerformanceRecordings {
    /// When the node of `row` in the recording `recording_id` finished each picture; the node whose
    /// graphics passes finished last on the most ticks when `None`. Refused for a row that is no
    /// node's, and for a recording [`Self::stretch_of`] refuses.
    pub fn pictures_of(
        &self,
        recording_id: &str,
        row: Option<u32>,
    ) -> Result<PicturesOfARecording> {
        pictures_in(&*self.recording_in_memory(recording_id)?, row)
    }
}

/// One tick of what drives a project, which counts anew from each change of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct TickOfAnEpoch {
    beat_epoch: u32,
    index: i64,
}

fn pictures_in(recording: &RecordingInMemory, row: Option<u32>) -> Result<PicturesOfARecording> {
    if let Some(row) = row
        && recording.rows.get(row as usize).map(|row| row.kind) != Some(KindOfARecordedRow::Node)
    {
        return Err(Error::Configuration(format!(
            "row {row} of the recording is not a node's"
        )));
    }
    let row = row.or_else(|| node_that_finishes_last(recording));
    let pictures = row.map_or_else(Vec::new, |row| pictures_of_the_node(recording, row));
    let ticks: Vec<_> = when_each_tick_began(recording).into_iter().collect();
    Ok(PicturesOfARecording {
        row,
        picture_count: pictures.len() as u32,
        pictures: bytes_of_the_pictures(&pictures),
        tick_count: ticks.len() as u32,
        ticks: bytes_of_the_ticks(&ticks),
    })
}

/// A picture a node finished.
#[derive(Debug, Clone, Copy)]
struct PictureFinished {
    finished_after_ns: u64,
    tick: Option<i64>,
}

/// The pictures of the node of `row`, in the order they were finished: what its passes on a tick
/// made, or each of its runs where none of its passes was on one.
fn pictures_of_the_node(recording: &RecordingInMemory, row: u32) -> Vec<PictureFinished> {
    let mut pictures: Vec<_> = when_its_passes_finished(recording, row)
        .into_iter()
        .map(|(tick, finished_after_ns)| PictureFinished {
            finished_after_ns,
            tick: Some(tick.index),
        })
        .collect();
    if pictures.is_empty() {
        pictures = outermost_blocks_of(&recording.rows[row as usize])
            .map(|run| PictureFinished {
                finished_after_ns: run.ended_after_ns(),
                tick: run.tick,
            })
            .collect();
    }
    pictures.sort_by_key(|picture| picture.finished_after_ns);
    pictures
}

/// When the last pass of each tick of the node of `row` finished, on whichever queue.
fn when_its_passes_finished(
    recording: &RecordingInMemory,
    row: u32,
) -> BTreeMap<TickOfAnEpoch, u64> {
    let mut finished = BTreeMap::new();
    for passes in recording.rows.iter().filter(|passes| {
        passes.under == Some(row)
            && matches!(
                passes.kind,
                KindOfARecordedRow::GraphicsPasses
                    | KindOfARecordedRow::ComputePasses
                    | KindOfARecordedRow::TransferPasses
            )
    }) {
        note_when_each_tick_finished(outermost_blocks_of(passes), &mut finished);
    }
    finished
}

fn note_when_each_tick_finished<'a>(
    blocks: impl Iterator<Item = &'a BlockInMemory>,
    finished: &mut BTreeMap<TickOfAnEpoch, u64>,
) {
    for block in blocks {
        let Some(index) = block.tick else { continue };
        let tick = TickOfAnEpoch {
            beat_epoch: block.beat_epoch,
            index,
        };
        let finished_after_ns = finished.entry(tick).or_default();
        *finished_after_ns = (*finished_after_ns).max(block.ended_after_ns());
    }
}

/// The node whose passes finished last on the most ticks, or whose runs did when no node had any:
/// the one a comp's picture leaves by. One that takes longer than a tick is last on few of them.
fn node_that_finishes_last(recording: &RecordingInMemory) -> Option<u32> {
    let nodes = || {
        (0..)
            .zip(&recording.rows)
            .filter(|(_, row)| row.kind == KindOfARecordedRow::Node)
    };
    let last_on_the_most_ticks = |finished: &dyn Fn(u32, &RowInMemory) -> BTreeMap<_, u64>| {
        let mut last_on_each_tick = BTreeMap::new();
        for (row, node) in nodes() {
            for (tick, finished_after_ns) in finished(row, node) {
                let last = last_on_each_tick
                    .entry(tick)
                    .or_insert((finished_after_ns, row));
                *last = (*last).max((finished_after_ns, row));
            }
        }
        let mut ticks_of_each_node = BTreeMap::<u32, usize>::new();
        for (_, row) in last_on_each_tick.into_values() {
            *ticks_of_each_node.entry(row).or_default() += 1;
        }
        ticks_of_each_node
            .into_iter()
            .max_by_key(|(_, ticks)| *ticks)
            .map(|(row, _)| row)
    };
    last_on_the_most_ticks(&|row, _| when_its_passes_finished(recording, row))
        .or_else(|| {
            last_on_the_most_ticks(&|_, node| {
                let mut finished = BTreeMap::new();
                note_when_each_tick_finished(outermost_blocks_of(node), &mut finished);
                finished
            })
        })
        .or_else(|| {
            nodes()
                .max_by_key(|(_, node)| outermost_blocks_of(node).count())
                .map(|(row, _)| row)
        })
}

/// When the first run on each tick of the project's beat began.
fn when_each_tick_began(recording: &RecordingInMemory) -> BTreeMap<TickOfAnEpoch, u64> {
    let the_beat = WhatARecordedTickCountsOnTheWire::Beat.number_in_a_stretch();
    let mut began = BTreeMap::new();
    for run in recording
        .rows
        .iter()
        .filter(|row| row.kind == KindOfARecordedRow::Node)
        .flat_map(outermost_blocks_of)
        .filter(|run| run.tick_counts == the_beat)
    {
        let Some(index) = run.tick else { continue };
        let tick = TickOfAnEpoch {
            beat_epoch: run.beat_epoch,
            index,
        };
        let began_after_ns = began.entry(tick).or_insert(run.began_after_ns);
        *began_after_ns = (*began_after_ns).min(run.began_after_ns);
    }
    began
}

/// The blocks of `row` inside of no other.
fn outermost_blocks_of(row: &RowInMemory) -> impl Iterator<Item = &BlockInMemory> {
    row.blocks_by_depth.first().into_iter().flatten()
}

fn bytes_of_the_pictures(pictures: &[PictureFinished]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut append = AppendsOneFactOfEach {
        of: pictures,
        to: &mut bytes,
    };
    append.fact(|picture| (picture.finished_after_ns as f64).to_le_bytes());
    append.fact(|picture| {
        picture
            .tick
            .map_or(f64::NAN, |tick| tick as f64)
            .to_le_bytes()
    });
    bytes
}

fn bytes_of_the_ticks(ticks: &[(TickOfAnEpoch, u64)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut append = AppendsOneFactOfEach {
        of: ticks,
        to: &mut bytes,
    };
    append.fact(|(_, began_after_ns)| (*began_after_ns as f64).to_le_bytes());
    append.fact(|(tick, _)| (tick.index as f64).to_le_bytes());
    append.fact(|(tick, _)| tick.beat_epoch.to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests;
