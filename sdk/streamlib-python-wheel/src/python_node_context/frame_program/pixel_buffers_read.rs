// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pixel buffers a tick copies out of after its answer: each by the
//! surface id a CPU write of it asks by, and the ticks whose copies are known
//! done.

use streamlib::sdk::iceoryx2::FrameProgramTickAnswered;

use super::FrameProgramState;
use super::frame::{FrameAnImportRead, FrameNamedForAnImport, ReadByOneImport};
use super::frames_named_for_one_import::FramesNamedForOneImport;

/// A tick whose answer named pixel buffers the GPU reads after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TickReadingPixelBuffers {
    pub(super) tick: u64,
    pub(super) batch_number: u64,
}

/// The ticks one program keeps waiting to see complete, at most: a queue
/// writing no timestamps never says that one did, and a write of a pixel
/// buffer read by one let go of still waits.
pub(super) const TICKS_READING_PIXEL_BUFFERS_KEPT: usize = 64;

/// The surface id of each pixel buffer `answered` names the GPU reading after
/// it. An answer names each by its place in the program's resources, which the
/// declaration named by `resources_named_by`: a surface by its id, and an
/// import by its stand-in, whose frame is the one `read_by_each_import` says it
/// read: the one the tick named, or an earlier one where that was retired or
/// the GPU still wrote it. Where that names no frame by a surface id, the
/// import may have read any of those `frames_named_for_each_import` holds for
/// it, so each is answered.
pub(super) fn surface_ids_of_the_pixel_buffers_read_after(
    answered: &FrameProgramTickAnswered,
    resources_named_by: &[String],
    read_by_each_import: &[ReadByOneImport],
    frames_named_for_each_import: &[FramesNamedForOneImport],
) -> Vec<String> {
    let mut surface_ids = Vec::new();
    for resource in answered.resources_of_the_pixel_buffers_read_after_the_answer() {
        let Some(named_by) = usize::try_from(resource)
            .ok()
            .and_then(|place| resources_named_by.get(place))
        else {
            continue;
        };
        let of_an_import = read_by_each_import
            .iter()
            .zip(frames_named_for_each_import)
            .find(|(of_a_slot, _)| of_a_slot.import == *named_by);
        match of_an_import {
            None => surface_ids.push(named_by.clone()),
            Some((of_a_slot, named)) => match &of_a_slot.read {
                FrameAnImportRead::Named { surface_id } => surface_ids.push(surface_id.clone()),
                FrameAnImportRead::NoFrame | FrameAnImportRead::NamedByNobody(_) => {
                    surface_ids.extend(named.surface_ids().map(str::to_string));
                }
            },
        }
    }
    surface_ids
}

/// The surface id of everything a tick may have read whose reads no answer
/// named, as it was never answered or its run was refused: each
/// resource its declaration named by `resources_named_by`, but for the
/// stand-ins `import_slots` holds, in whose place come the frame this tick
/// named in `frame_of_each_import` and those named before it that
/// `frames_named_for_each_import` holds, as an import may read an earlier one.
pub(super) fn surface_ids_a_tick_may_have_read(
    resources_named_by: &[String],
    import_slots: &[String],
    frame_of_each_import: &[Option<FrameNamedForAnImport>],
    frames_named_for_each_import: &[FramesNamedForOneImport],
) -> Vec<String> {
    resources_named_by
        .iter()
        .filter(|named_by| !import_slots.contains(named_by))
        .cloned()
        .chain(
            frame_of_each_import
                .iter()
                .flatten()
                .map(|frame| frame.surface_id.clone()),
        )
        .chain(
            frames_named_for_each_import
                .iter()
                .flat_map(FramesNamedForOneImport::surface_ids)
                .map(str::to_string),
        )
        .collect()
}

impl FrameProgramState {
    /// Keep `reading` until it is found complete, letting go of the oldest
    /// past [`TICKS_READING_PIXEL_BUFFERS_KEPT`].
    pub(super) fn keep_a_tick_reading_pixel_buffers(&mut self, reading: TickReadingPixelBuffers) {
        let past = (self.ticks_reading_pixel_buffers.len() + 1)
            .saturating_sub(TICKS_READING_PIXEL_BUFFERS_KEPT);
        self.ticks_reading_pixel_buffers.drain(..past);
        self.ticks_reading_pixel_buffers.push(reading);
    }

    /// The latest batch, of the ticks kept, whose own GPU time `answered`
    /// carries, that tick and those numbered before it kept no longer. A tick
    /// not kept says nothing of the others: one that submitted nothing is
    /// named complete at once. It is the batch's number that is answered, as it
    /// orders the ticks of every program of this helper, whose reads end with it
    /// too; a tick's own number orders its program's alone.
    pub(super) fn latest_batch_found_complete_by(
        &mut self,
        answered: &FrameProgramTickAnswered,
    ) -> Option<u64> {
        let latest_completed = self
            .ticks_reading_pixel_buffers
            .iter()
            .filter(|reading| {
                answered
                    .gpu_times_carried()
                    .iter()
                    .any(|time| time.tick == reading.tick)
            })
            .map(|reading| reading.batch_number)
            .max()?;
        self.ticks_reading_pixel_buffers
            .retain(|reading| reading.batch_number > latest_completed);
        Some(latest_completed)
    }
}
