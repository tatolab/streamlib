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
use super::recording_read_into_memory::{BlockInMemory, RecordingInMemory};
use super::stretch_of_a_saved_recording::PartOfARecording;
use super::totals_of_a_saved_recording::{
    blocks_taken_together, first_of_each_name, time_any_of_them_covers,
};
use crate::core::Result;

/// How many of what ran the longest before a late picture it is answered with.
const MOST_OF_WHAT_RAN: usize = 8;

impl SavedPerformanceRecordings {
    /// The pictures the node of `row` in the recording `recording_id`, or the one the comp's picture
    /// leaves by for `None`, finished more than `late_after_ns` after the one before, or more than
    /// one and a half times the median gap for `None`: the `at_most` latest, the latest first.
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
    let (row, pictures) = pictures_in_order(recording, row)?;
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
    let first_of_each_name = first_of_each_name(recording);
    Ok(ListLatePicturesToolResult {
        row,
        node: row.and_then(|row| recording.name_of_the_node_of(row)),
        picture_count: pictures.len() as u32,
        median_gap_ns,
        late_after_ns,
        late_picture_count,
        late_pictures: late
            .into_iter()
            .map(|pair| a_late_picture(recording, pair, &ticks_began, &first_of_each_name))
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
    first_of_each_name: &[u32],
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
        processor_time_of_the_runs_that_ended_ns: processor_time_of_the_runs_that_ended_in_it(
            recording, gap, pair,
        ),
        graphics_card_ran_passes_for_ns: time_of(&[
            KindOfARecordedRow::GraphicsPasses,
            KindOfARecordedRow::ComputePasses,
            KindOfARecordedRow::TransferPasses,
        ]),
        waited_on_the_graphics_card_for_ns: time_of(&[KindOfARecordedRow::Waits]),
        shaders_compiled_for_ns: time_of(&[KindOfARecordedRow::ShaderCompiles]),
        ran_the_longest: what_ran_the_longest(recording, gap, first_of_each_name),
    })
}

/// The outermost blocks of every row of `kinds` that are on `part` or touch it.
fn outermost_blocks_on<'a>(
    recording: &'a RecordingInMemory,
    part: PartOfARecording,
    kinds: &'a [KindOfARecordedRow],
) -> impl Iterator<Item = &'a BlockInMemory> {
    recording
        .rows
        .iter()
        .filter(|row| kinds.contains(&row.kind))
        .filter_map(|row| row.blocks_by_depth.first())
        .flat_map(move |outermost| &outermost[part.places_of_those_around_it(outermost)])
}

/// How long at least one block of a row of `kinds` was running on `part`.
fn time_any_was_running(
    recording: &RecordingInMemory,
    part: PartOfARecording,
    kinds: &[KindOfARecordedRow],
) -> u64 {
    let mut running: Vec<_> = outermost_blocks_on(recording, part, kinds)
        .map(|block| part.what_it_holds_of(block))
        .collect();
    running.sort_unstable();
    time_any_of_them_covers(running.into_iter())
}

/// The processor time of the runs that ended after the first of `pair` finished and no later than
/// the second, each whole; `None` where none of them says.
fn processor_time_of_the_runs_that_ended_in_it(
    recording: &RecordingInMemory,
    gap: PartOfARecording,
    pair: &[PictureFinished],
) -> Option<u64> {
    outermost_blocks_on(recording, gap, &[KindOfARecordedRow::Node])
        .filter(|run| {
            run.ended_after_ns() > pair[0].finished_after_ns
                && run.ended_after_ns() <= pair[1].finished_after_ns
        })
        .filter_map(|run| run.processor_time.ns())
        .reduce(u64::saturating_add)
}

/// What ran the longest on `part`, the longest first: each node's runs, each of its passes, waits,
/// shader compiles and requests the engine handled, and each step its code marks outside of its runs; those inside of them are left
/// out.
fn what_ran_the_longest(
    recording: &RecordingInMemory,
    part: PartOfARecording,
    first_of_each_name: &[u32],
) -> Vec<RanBeforeALatePicture> {
    let mut ran: Vec<_> = blocks_taken_together(recording, part, first_of_each_name)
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
