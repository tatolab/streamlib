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

/// The surface id of each pixel buffer `answered` names the GPU reading after
/// it. An answer names each by its place in the program's resources, which the
/// declaration named by `resources_named_by`: a surface by its id, and an
/// import by the stand-in `import_slots` holds, whose frame this tick named
/// in `frame_of_each_import`.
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
    /// The batch of each earlier tick that read pixel buffers and whose GPU
    /// time `answered` carries, so the GPU has run it; each is named once.
    pub(super) fn batches_found_complete_by(
        &mut self,
        answered: &FrameProgramTickAnswered,
    ) -> Vec<u64> {
        let gpu_times = answered.gpu_times_carried();
        self.ticks_reading_pixel_buffers
            .extract_if(.., |reading| {
                gpu_times.iter().any(|time| time.tick == reading.tick)
            })
            .map(|reading| reading.batch_number)
            .collect()
    }
}
