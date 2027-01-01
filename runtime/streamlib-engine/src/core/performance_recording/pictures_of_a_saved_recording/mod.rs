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
use super::stretch_of_a_saved_recording::{AppendsOneFactOfEach, MOST_ANSWERED};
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

/// One tick of what drives a run, which counts anew from each change of the project's beat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct TickOfAnEpoch {
    pub(super) beat_epoch: u32,
    /// What it counts, as a stretch's blocks number it.
    pub(super) counts: u8,
    pub(super) index: i64,
}

impl TickOfAnEpoch {
    /// The tick `block` was on.
    pub(super) fn of(block: &BlockInMemory) -> Option<Self> {
        Some(Self {
            beat_epoch: block.beat_epoch,
            counts: block.tick_counts,
            index: block.tick()?,
        })
    }

    /// Whether every node of the project counts it, as none does another's own interval.
    fn is_the_projects(self) -> bool {
        self.counts != WhatARecordedTickCountsOnTheWire::Interval.number_in_a_stretch()
    }
}

/// The row of the node of `row`, of the one that finishes last when `None`, and its pictures in the
/// order they were finished; `None` when no node ran. Refused for a row that is no node's.
pub(super) fn pictures_in_order(
    recording: &RecordingInMemory,
    row: Option<u32>,
) -> Result<Option<(u32, Vec<PictureFinished>)>> {
    if let Some(row) = row
        && recording.rows.get(row as usize).map(|row| row.kind) != Some(KindOfARecordedRow::Node)
    {
        return Err(Error::Configuration(format!(
            "row {row} of the recording is not a node's"
        )));
    }
    let passes_of_each_node = passes_of_each_node(recording);
    Ok(row
        .or_else(|| node_that_finishes_last(recording, &passes_of_each_node))
        .map(|row| {
            (
                row,
                pictures_of_the_node(recording, row, &passes_of_each_node),
            )
        }))
}

fn pictures_in(recording: &RecordingInMemory, row: Option<u32>) -> Result<PicturesOfARecording> {
    let (row, pictures) = pictures_in_order(recording, row)?
        .map_or((None, Vec::new()), |(row, pictures)| (Some(row), pictures));
    if pictures.len() > MOST_ANSWERED {
        return Err(Error::Configuration(format!(
            "the node finished more than {MOST_ANSWERED} pictures; read a stretch of it instead"
        )));
    }
    let ticks: Vec<_> = when_each_tick_began(recording).into_iter().collect();
    Ok(PicturesOfARecording {
        row,
        picture_count: pictures.len() as u32,
        pictures: bytes_of_the_pictures(&pictures),
        tick_count: ticks.len() as u32,
        ticks: bytes_of_the_ticks(&ticks),
    })
}

/// The row of the node of `row`, of the one that finishes last when `None`, and when each of its
/// pictures was finished, in that order. `None` when no node ran.
pub(super) fn when_a_node_finished_its_pictures(
    recording: &RecordingInMemory,
    row: Option<u32>,
) -> Option<(u32, Vec<u64>)> {
    let passes_of_each_node = passes_of_each_node(recording);
    let row = row.or_else(|| node_that_finishes_last(recording, &passes_of_each_node))?;
    let finished_after_ns = pictures_of_the_node(recording, row, &passes_of_each_node)
        .into_iter()
        .map(|picture| picture.finished_after_ns)
        .collect();
    Some((row, finished_after_ns))
}

/// A picture a node finished.
#[derive(Debug, Clone, Copy)]
pub(super) struct PictureFinished {
    pub(super) finished_after_ns: u64,
    pub(super) tick: Option<TickOfAnEpoch>,
}

/// When each tick was finished.
type WhenEachTickFinished = BTreeMap<TickOfAnEpoch, u64>;

/// When the last pass of each tick of each node finished, on whichever queue, by the node's row.
fn passes_of_each_node(recording: &RecordingInMemory) -> BTreeMap<u32, WhenEachTickFinished> {
    let mut of_each_node = BTreeMap::<u32, WhenEachTickFinished>::new();
    for passes in recording.rows.iter().filter(|row| {
        matches!(
            row.kind,
            KindOfARecordedRow::GraphicsPasses
                | KindOfARecordedRow::ComputePasses
                | KindOfARecordedRow::TransferPasses
        )
    }) {
        let Some(node) = passes.under else { continue };
        note_when_each_tick_finished(passes, of_each_node.entry(node).or_default());
    }
    of_each_node
}

fn note_when_each_tick_finished(row: &RowInMemory, finished: &mut WhenEachTickFinished) {
    for block in outermost_blocks_of(row) {
        let Some(tick) = TickOfAnEpoch::of(block) else {
            continue;
        };
        let finished_after_ns = finished.entry(tick).or_default();
        *finished_after_ns = (*finished_after_ns).max(block.ended_after_ns());
    }
}

/// The pictures of the node of `row`, in the order they were finished: what its passes on a tick
/// made, and each of its runs on a tick with none, or on no tick.
fn pictures_of_the_node(
    recording: &RecordingInMemory,
    row: u32,
    passes_of_each_node: &BTreeMap<u32, WhenEachTickFinished>,
) -> Vec<PictureFinished> {
    let of_its_passes = passes_of_each_node.get(&row);
    let runs_without_passes = outermost_blocks_of(&recording.rows[row as usize])
        .map(|run| PictureFinished {
            finished_after_ns: run.ended_after_ns(),
            tick: TickOfAnEpoch::of(run),
        })
        .filter(|run| {
            run.tick
                .is_none_or(|tick| of_its_passes.is_none_or(|passes| !passes.contains_key(&tick)))
        });
    let mut pictures: Vec<_> = of_its_passes
        .into_iter()
        .flatten()
        .map(|(tick, finished_after_ns)| PictureFinished {
            finished_after_ns: *finished_after_ns,
            tick: Some(*tick),
        })
        .chain(runs_without_passes)
        .collect();
    pictures.sort_by_key(|picture| picture.finished_after_ns);
    pictures
}

/// The node whose passes finished last on the most of the project's ticks, or whose runs did when
/// no node had any: the one a comp's picture leaves by. One that takes longer than a tick is last
/// on few of them. With every node on its own interval, the one that ran the most.
fn node_that_finishes_last(
    recording: &RecordingInMemory,
    passes_of_each_node: &BTreeMap<u32, WhenEachTickFinished>,
) -> Option<u32> {
    let runs_of_each_node: BTreeMap<u32, WhenEachTickFinished> = (0..)
        .zip(&recording.rows)
        .filter(|(_, row)| row.kind == KindOfARecordedRow::Node)
        .map(|(row, node)| {
            let mut finished = BTreeMap::new();
            note_when_each_tick_finished(node, &mut finished);
            (row, finished)
        })
        .collect();
    last_on_the_most_ticks(passes_of_each_node)
        .or_else(|| last_on_the_most_ticks(&runs_of_each_node))
        .or_else(|| {
            runs_of_each_node
                .into_keys()
                .max_by_key(|row| outermost_blocks_of(&recording.rows[*row as usize]).count())
        })
}

/// The row whose ticks finished after every other's on the most of the project's ticks.
fn last_on_the_most_ticks(finished: &BTreeMap<u32, WhenEachTickFinished>) -> Option<u32> {
    let mut last_on_each_tick = BTreeMap::new();
    for (row, ticks) in finished {
        for (tick, finished_after_ns) in ticks.iter().filter(|(tick, _)| tick.is_the_projects()) {
            let last = last_on_each_tick
                .entry(tick)
                .or_insert((finished_after_ns, row));
            *last = (*last).max((finished_after_ns, row));
        }
    }
    let mut ticks_of_each_row = BTreeMap::<u32, usize>::new();
    for (_, row) in last_on_each_tick.into_values() {
        *ticks_of_each_row.entry(*row).or_default() += 1;
    }
    ticks_of_each_row
        .into_iter()
        .max_by_key(|(_, ticks)| *ticks)
        .map(|(row, _)| row)
}

/// When the first run on `tick` of the project's began.
pub(super) fn when_a_tick_began(recording: &RecordingInMemory, tick: TickOfAnEpoch) -> Option<u64> {
    runs_on_the_projects_ticks(recording)
        .filter(|(on, _)| *on == tick)
        .map(|(_, began_after_ns)| began_after_ns)
        .min()
}

/// When the first run on each of the project's ticks began.
pub(super) fn when_each_tick_began(recording: &RecordingInMemory) -> BTreeMap<TickOfAnEpoch, u64> {
    let mut began = BTreeMap::new();
    for (tick, run_began_after_ns) in runs_on_the_projects_ticks(recording) {
        let began_after_ns = began.entry(tick).or_insert(run_began_after_ns);
        *began_after_ns = (*began_after_ns).min(run_began_after_ns);
    }
    began
}

/// The tick and the beginning of every run on one of the project's.
fn runs_on_the_projects_ticks(
    recording: &RecordingInMemory,
) -> impl Iterator<Item = (TickOfAnEpoch, u64)> {
    recording
        .rows
        .iter()
        .filter(|row| row.kind == KindOfARecordedRow::Node)
        .flat_map(outermost_blocks_of)
        .filter_map(|run| Some((TickOfAnEpoch::of(run)?, run.began_after_ns)))
        .filter(|(tick, _)| tick.is_the_projects())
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
            .map_or(f64::NAN, |tick| tick.index as f64)
            .to_le_bytes()
    });
    append.fact(|picture| picture.tick.map_or(0, |tick| tick.beat_epoch).to_le_bytes());
    append.fact(|picture| [picture.tick.map_or(0, |tick| tick.counts)]);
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
