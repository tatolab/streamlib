// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pixel buffers a tick copies out of after its answer: each by the
//! surface id a CPU write of it asks by, and the ticks whose copies are known
//! done.

use streamlib::sdk::iceoryx2::FrameProgramTickAnswered;

use super::FrameProgramState;
use super::frame::FrameNamedForAnImport;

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
/// import by the stand-in `import_slots` holds, whose frame this tick named
/// in `frame_of_each_import`: the one it read, as only a frame whose GPU writes
/// signal a timeline is left for the one before, and a pixel buffer has none.
pub(super) fn surface_ids_of_the_pixel_buffers_read_after(
    answered: &FrameProgramTickAnswered,
    resources_named_by: &[String],
    import_slots: &[String],
    frame_of_each_import: &[Option<FrameNamedForAnImport>],
) -> Vec<String> {
    answered
        .resources_of_the_pixel_buffers_read_after_the_answer()
        .filter_map(|resource| {
            let named_by = resources_named_by.get(usize::try_from(resource).ok()?)?;
            match import_slots.iter().position(|slot| slot == named_by) {
                Some(import) => frame_of_each_import
                    .get(import)?
                    .as_ref()
                    .map(|frame| frame.surface_id.clone()),
                None => Some(named_by.clone()),
            }
        })
        .collect()
}

/// The surface id of everything a tick never answered may have read: each
/// resource its declaration named by `resources_named_by`, but for the
/// stand-ins `import_slots` holds, in whose place comes the frame this tick
/// named in `frame_of_each_import`.
pub(super) fn surface_ids_a_tick_may_have_read(
    resources_named_by: &[String],
    import_slots: &[String],
    frame_of_each_import: &[Option<FrameNamedForAnImport>],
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

    /// The batch of each earlier tick that read pixel buffers, up to the
    /// newest whose GPU time `answered` carries: a program's ticks complete in
    /// their order, so the GPU has run those whose own time never came too. Each
    /// is named once.
    pub(super) fn batches_found_complete_by(
        &mut self,
        answered: &FrameProgramTickAnswered,
    ) -> Vec<u64> {
        let newest_completed = answered
            .gpu_times_carried()
            .iter()
            .map(|time| time.tick)
            .max();
        self.ticks_reading_pixel_buffers
            .extract_if(.., |reading| Some(reading.tick) <= newest_completed)
            .map(|reading| reading.batch_number)
            .collect()
    }
}
