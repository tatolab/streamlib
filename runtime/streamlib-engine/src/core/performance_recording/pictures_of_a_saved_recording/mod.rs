// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a node of a saved recording finished each picture, and when each tick of the project's beat
//! began.

use std::collections::{BTreeMap, BTreeSet};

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
    /// When the node of `row` in the recording `recording_id` finished each picture; the one the
    /// comp's picture leaves by when `None`. Refused for a row that is no node's, and for a
    /// recording [`Self::stretch_of`] refuses.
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

/// The row of the node of `row`, of the one the comp's picture leaves by when `None`, and its
/// pictures in the order they were finished; neither when no node ran. Refused for a row that is no
/// node's.
pub(super) fn pictures_in_order(
    recording: &RecordingInMemory,
    row: Option<u32>,
) -> Result<(Option<u32>, Vec<PictureFinished>)> {
    if let Some(row) = row
        && recording.rows.get(row as usize).map(|row| row.kind) != Some(KindOfARecordedRow::Node)
    {
        return Err(Error::Configuration(format!(
            "row {row} of the recording is not a node's"
        )));
    }
    let passes_of_each_node = passes_of_each_node(recording);
    let row = row.or_else(|| node_the_picture_leaves_by(recording, &passes_of_each_node));
    let pictures = row.map_or_else(Vec::new, |row| {
        pictures_of_the_node(recording, row, &passes_of_each_node)
    });
    Ok((row, pictures))
}

fn pictures_in(recording: &RecordingInMemory, row: Option<u32>) -> Result<PicturesOfARecording> {
    let (row, pictures) = pictures_in_order(recording, row)?;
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

/// The row of the node of `row`, of the one the comp's picture leaves by when `None`, and when each
/// of its pictures was finished, in that order. `None` when no node ran.
pub(super) fn when_a_node_finished_its_pictures(
    recording: &RecordingInMemory,
    row: Option<u32>,
) -> Option<(u32, Vec<u64>)> {
    let passes_of_each_node = passes_of_each_node(recording);
    let row = row.or_else(|| node_the_picture_leaves_by(recording, &passes_of_each_node))?;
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
    for (node, passes) in rows_of_passes(recording) {
        note_when_each_tick_finished(
            every_block_of(passes),
            of_each_node.entry(node).or_default(),
        );
    }
    of_each_node
}

/// The rows of passes on a queue of the graphics card, each with the row of its node.
fn rows_of_passes(recording: &RecordingInMemory) -> impl Iterator<Item = (u32, &RowInMemory)> {
    recording
        .rows
        .iter()
        .filter(|row| {
            matches!(
                row.kind,
                KindOfARecordedRow::GraphicsPasses
                    | KindOfARecordedRow::ComputePasses
                    | KindOfARecordedRow::TransferPasses
            )
        })
        .filter_map(|passes| Some((passes.under?, passes)))
}

fn note_when_each_tick_finished<'a>(
    blocks: impl Iterator<Item = &'a BlockInMemory>,
    finished: &mut WhenEachTickFinished,
) {
    for block in blocks {
        let Some(tick) = TickOfAnEpoch::of(block) else {
            continue;
        };
        let finished_after_ns = finished.entry(tick).or_default();
        *finished_after_ns = (*finished_after_ns).max(block.ended_after_ns());
    }
}

/// When the last pass of each run of the node of `row` that its passes do not name the tick of
/// finished, by when the run began: one on no tick, or on an interval of the node's own.
///
/// Such a pass does not say which run began it. It is taken for the last of them to begin before it,
/// which is the one after its own when that one began before the card came to the pass, and for none
/// once the card came to a later run's, as one the node began between its runs is.
fn passes_of_each_run_they_do_not_name(
    recording: &RecordingInMemory,
    row: u32,
    passes_on_each_tick: Option<&WhenEachTickFinished>,
) -> BTreeMap<u64, u64> {
    let mut not_named = BTreeSet::new();
    let mut began_on_each_tick = BTreeMap::new();
    for run in outermost_blocks_of(&recording.rows[row as usize]) {
        match TickOfAnEpoch::of(run) {
            Some(tick)
                if tick.is_the_projects()
                    || passes_on_each_tick.is_some_and(|passes| passes.contains_key(&tick)) =>
            {
                began_on_each_tick.entry(tick).or_insert(run.began_after_ns);
            }
            _ => {
                not_named.insert(run.began_after_ns);
            }
        }
    }
    let mut finished = BTreeMap::new();
    if not_named.is_empty() {
        return finished;
    }
    let mut passes: Vec<_> = rows_of_passes(recording)
        .filter(|(node, _)| *node == row)
        .flat_map(|(_, passes)| every_block_of(passes))
        .collect();
    passes.sort_by_key(|pass| pass.began_after_ns);
    let mut latest_named_run_began = None;
    for pass in passes {
        if let Some(tick) = TickOfAnEpoch::of(pass) {
            latest_named_run_began =
                latest_named_run_began.max(began_on_each_tick.get(&tick).copied());
        } else if let Some(run_began) = not_named.range(..=pass.began_after_ns).next_back()
            && latest_named_run_began < Some(*run_began)
        {
            let finished_after_ns = finished.entry(*run_began).or_default();
            *finished_after_ns = pass.ended_after_ns().max(*finished_after_ns);
        }
    }
    finished
}

/// The pictures of the node of `row`, in the order they were finished: what its passes on a tick
/// made, or those of a run whose tick they do not name, and each of its runs with none.
fn pictures_of_the_node(
    recording: &RecordingInMemory,
    row: u32,
    passes_of_each_node: &BTreeMap<u32, WhenEachTickFinished>,
) -> Vec<PictureFinished> {
    let of_its_passes = passes_of_each_node.get(&row);
    let of_runs_they_do_not_name =
        passes_of_each_run_they_do_not_name(recording, row, of_its_passes);
    let of_its_runs = outermost_blocks_of(&recording.rows[row as usize])
        .map(|run| (run, TickOfAnEpoch::of(run)))
        .filter(|(_, tick)| {
            tick.is_none_or(|tick| of_its_passes.is_none_or(|passes| !passes.contains_key(&tick)))
        })
        .map(|(run, tick)| PictureFinished {
            finished_after_ns: of_runs_they_do_not_name
                .get(&run.began_after_ns)
                .copied()
                .unwrap_or_else(|| run.ended_after_ns()),
            tick,
        });
    let mut pictures: Vec<_> = of_its_passes
        .into_iter()
        .flatten()
        .map(|(tick, finished_after_ns)| PictureFinished {
            finished_after_ns: *finished_after_ns,
            tick: Some(*tick),
        })
        .chain(of_its_runs)
        .collect();
    pictures.sort_by_key(|picture| picture.finished_after_ns);
    pictures
}

/// The node a comp's picture leaves by: of those with passes on the project's ticks, or with runs on
/// them when none had passes, one whose messages reach no other, and of several the one that
/// finished last on the most ticks. With every node on its own interval, the one that ran the most.
fn node_the_picture_leaves_by(
    recording: &RecordingInMemory,
    passes_of_each_node: &BTreeMap<u32, WhenEachTickFinished>,
) -> Option<u32> {
    let runs_of_each_node: BTreeMap<u32, WhenEachTickFinished> = (0..)
        .zip(&recording.rows)
        .filter(|(_, row)| row.kind == KindOfARecordedRow::Node)
        .map(|(row, node)| {
            let mut finished = BTreeMap::new();
            note_when_each_tick_finished(outermost_blocks_of(node), &mut finished);
            (row, finished)
        })
        .collect();
    let sent_to = recording.which_node_sent_to_which();
    last_on_the_most_ticks(&those_that_feed_no_other(passes_of_each_node, &sent_to))
        .or_else(|| last_on_the_most_ticks(&those_that_feed_no_other(&runs_of_each_node, &sent_to)))
        .or_else(|| {
            runs_of_each_node
                .keys()
                .copied()
                .max_by_key(|row| outermost_blocks_of(&recording.rows[*row as usize]).count())
        })
}

/// Those of the nodes `finished` on the project's ticks whose messages reach no other of them, by
/// way of any node. One that another's messages come back from does not count as another.
fn those_that_feed_no_other<'a>(
    finished: &'a BTreeMap<u32, WhenEachTickFinished>,
    sent_to: &BTreeSet<(u32, u32)>,
) -> BTreeMap<u32, &'a WhenEachTickFinished> {
    let on_the_projects_ticks: BTreeMap<_, _> = finished
        .iter()
        .filter(|(_, ticks)| ticks.keys().any(|tick| tick.is_the_projects()))
        .map(|(row, ticks)| (*row, ticks))
        .collect();
    let reached_from: BTreeMap<_, _> = on_the_projects_ticks
        .keys()
        .map(|row| (*row, rows_reached_from(*row, sent_to)))
        .collect();
    on_the_projects_ticks
        .into_iter()
        .filter(|(row, _)| {
            !reached_from[row].iter().any(|reached| {
                reached_from
                    .get(reached)
                    .is_some_and(|from_there| !from_there.contains(row))
            })
        })
        .collect()
}

/// Every row that messages of `row` reach, by way of any others.
fn rows_reached_from(row: u32, sent_to: &BTreeSet<(u32, u32)>) -> BTreeSet<u32> {
    let mut reached = BTreeSet::new();
    let mut to_follow = vec![row];
    while let Some(sender) = to_follow.pop() {
        for (_, reader) in sent_to.range((sender, 0)..=(sender, u32::MAX)) {
            if reached.insert(*reader) {
                to_follow.push(*reader);
            }
        }
    }
    reached
}

/// The row whose ticks finished after every other's on the most of the project's ticks.
fn last_on_the_most_ticks(finished: &BTreeMap<u32, &WhenEachTickFinished>) -> Option<u32> {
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

/// Every block of `row`. One that began before the one before it ended counts as inside of it.
fn every_block_of(row: &RowInMemory) -> impl Iterator<Item = &BlockInMemory> {
    row.blocks_by_depth.iter().flatten()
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
