// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pictures of a saved recording that came late after the one before, each with what was running
//! in between and for how long.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    KindOfARecordedRow, LatePictureOfARecording, ListLatePicturesToolResult, RanBeforeALatePicture,
};

use super::SavedPerformanceRecordings;
use super::one_block_of_a_saved_recording::{median_of, what_a_tick_counts};
use super::pictures_of_a_saved_recording::{
    PictureFinished, TickOfAnEpoch, pictures_in_order, when_each_tick_began,
};
use super::questions_of_a_saved_recording::how_many_rows_to_answer;
use super::recording_read_into_memory::RecordingInMemory;
use super::stretch_of_a_saved_recording::PartOfARecording;
use super::totals_of_a_saved_recording::blocks_taken_together;
use crate::core::Result;

/// How many of what ran the longest before a late picture it is answered with.
const MOST_OF_WHAT_RAN: usize = 8;

impl SavedPerformanceRecordings {
    /// The pictures the node of `row` in the recording `recording_id`, of the one that finishes last
    /// for `None`, finished more than `late_after_ns` after the one before, or more than one and a
    /// half times the median gap for `None`: the `at_most` latest, the latest first.
    pub fn late_pictures_of(
        &self,
        recording_id: &str,
        row: Option<u32>,
        late_after_ns: Option<u64>,
        at_most: Option<u32>,
    ) -> Result<ListLatePicturesToolResult> {
        let at_most = how_many_rows_to_answer(at_most)?;
        late_pictures_in(
            &*self.recording_in_memory(recording_id)?,
            row,
            late_after_ns,
            at_most,
        )
    }
}

fn late_pictures_in(
    recording: &RecordingInMemory,
    row: Option<u32>,
    late_after_ns: Option<u64>,
    at_most: usize,
) -> Result<ListLatePicturesToolResult> {
    let pictures = pictures_in_order(recording, row)?;
    let (row, pictures) =
        pictures.map_or((None, Vec::new()), |(row, pictures)| (Some(row), pictures));
    let mut gaps: Vec<_> = pictures.windows(2).map(gap_ns).collect();
    let median_gap_ns = median_of(&mut gaps);
    let late_after_ns = late_after_ns.unwrap_or(median_gap_ns.saturating_add(median_gap_ns / 2));
    let mut late: Vec<_> = pictures
        .windows(2)
        .filter(|pair| gap_ns(pair) > late_after_ns)
        .collect();
    let late_picture_count = late.len() as u32;
    late.sort_by_key(|pair| Reverse(gap_ns(pair)));
    late.truncate(at_most);
    let ticks_began = when_each_tick_began(recording);
    Ok(ListLatePicturesToolResult {
        row,
        node: row.and_then(|row| recording.name_of_the_node_of(row)),
        picture_count: pictures.len() as u32,
        median_gap_ns,
        late_after_ns,
        late_picture_count,
        late_pictures: late
            .into_iter()
            .map(|pair| a_late_picture(recording, pair, &ticks_began))
            .collect::<Result<_>>()?,
    })
}

/// How long after the first of `pair` the second was finished.
fn gap_ns(pair: &[PictureFinished]) -> u64 {
    pair[1].finished_after_ns - pair[0].finished_after_ns
}

/// The second picture of `pair`, and what ran from the first finishing to its own finishing.
fn a_late_picture(
    recording: &RecordingInMemory,
    pair: &[PictureFinished],
    ticks_began: &BTreeMap<TickOfAnEpoch, u64>,
) -> Result<LatePictureOfARecording> {
    let [before, picture] = [pair[0], pair[1]];
    let gap = PartOfARecording::of(
        recording,
        Some(before.finished_after_ns),
        Some(picture.finished_after_ns),
    )?;
    let time_of = |kinds: &[KindOfARecordedRow]| time_any_was_running(recording, gap, kinds);
    Ok(LatePictureOfARecording {
        finished_after_ns: picture.finished_after_ns,
        gap_ns: gap_ns(pair),
        tick: picture.tick.map(|tick| tick.index),
        tick_counts: picture
            .tick
            .and_then(|tick| what_a_tick_counts(tick.counts)),
        beat_epoch: picture.tick.map(|tick| tick.beat_epoch),
        its_tick_began_after_ns: picture
            .tick
            .and_then(|tick| ticks_began.get(&tick).copied()),
        nodes_ran_for_ns: time_of(&[KindOfARecordedRow::Node]),
        graphics_card_ran_passes_for_ns: time_of(&[
            KindOfARecordedRow::GraphicsPasses,
            KindOfARecordedRow::ComputePasses,
            KindOfARecordedRow::TransferPasses,
        ]),
        waited_on_the_graphics_card_for_ns: time_of(&[KindOfARecordedRow::Waits]),
        shaders_compiled_for_ns: time_of(&[KindOfARecordedRow::ShaderCompiles]),
        ran_the_longest: what_ran_the_longest(recording, gap),
    })
}

/// How long at least one block of a row of `kinds` was running on `part`.
fn time_any_was_running(
    recording: &RecordingInMemory,
    part: PartOfARecording,
    kinds: &[KindOfARecordedRow],
) -> u64 {
    let mut running: Vec<_> = recording
        .rows
        .iter()
        .filter(|row| kinds.contains(&row.kind))
        .filter_map(|row| row.blocks_by_depth.first())
        .flat_map(|outermost| &outermost[part.places_of_those_around_it(outermost)])
        .map(|block| part.what_it_holds_of(block))
        .collect();
    running.sort_unstable();
    let mut counted_to = 0;
    running
        .into_iter()
        .map(|(from_ns, to_ns)| {
            let time = to_ns.saturating_sub(from_ns.max(counted_to));
            counted_to = counted_to.max(to_ns);
            time
        })
        .sum()
}

/// What ran the longest on `part`, the longest first: each node's runs, each of its passes, waits and
/// shader compiles, and nothing that ran inside of another.
fn what_ran_the_longest(
    recording: &RecordingInMemory,
    part: PartOfARecording,
) -> Vec<RanBeforeALatePicture> {
    let mut ran: Vec<_> = blocks_taken_together(recording, part)
        .into_iter()
        .filter(|blocks| blocks.inside_of.is_none() && blocks.lasted_ns_in_the_part > 0)
        .collect();
    ran.sort_by_key(|blocks| Reverse(blocks.lasted_ns_in_the_part));
    ran.truncate(MOST_OF_WHAT_RAN);
    ran.into_iter()
        .map(|blocks| RanBeforeALatePicture {
            name: recording.names[blocks.name as usize].clone(),
            kind: recording.rows[blocks.row as usize].kind,
            row: blocks.row,
            node: recording.name_of_the_node_of(blocks.row),
            block_count: blocks.times.len() as u32,
            lasted_ns_in_all: blocks.lasted_ns_in_the_part,
        })
        .collect()
}

#[cfg(test)]
mod tests;
