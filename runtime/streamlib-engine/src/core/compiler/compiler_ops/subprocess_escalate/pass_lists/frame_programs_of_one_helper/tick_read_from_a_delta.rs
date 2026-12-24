// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One frame's delta read into the tick it hands its program, each value
//! checked against the layout the program's declaration was answered with.

use std::sync::Arc;

use super::super::super::graphics::why_a_viewport_and_scissor_are_refused;
use super::super::frame_program_delta_layout::FRAME_PROGRAM_DELTA_LAYOUT_VERSION;
use super::super::frame_program_resolved::{
    FrameProgramResolved, FrameProgramTick, PassKindResolvedOnce, PassValuesForOneTick,
};
use super::super::imported_versions_leased::{
    ImportedVersionReadByOneSlot, VersionsNotedOfTheLatestTick,
};
use super::{DeltaRefused, FrameProgramOfOneEpoch};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestExtent;
use crate::core::context::GpuContextLimitedAccess;
use crate::iceoryx2::{FrameProgramDelta, FrameProgramDeltaImportedSlot, FrameProgramTickRefusal};

/// The tick `delta` hands `current`, its values borrowed from its arena by
/// the program's layout. Refused, before anything of the program changes:
/// for a flag no delta has, a beat tick named without its flag, a layout
/// version or arena other than the layout's, or a value not within the arena;
/// for an extent where nothing follows one; for a selector's choice past its
/// candidates; for a draw's viewport and scissor [`why_a_viewport_and_scissor_are_refused`] refuses
/// over its render area; for an imported frame no claim table here
/// publishes, one retired since where the slot may read none from before in
/// its place, one its producer has since rehanded, or one of a kind, format
/// or usage its slot does not take; and for an extent the program cannot
/// follow. A frame a slot of a texture can sample only through a copy is
/// taken. The tick carries the extent for
/// [`run_one_tick`](super::run_one_tick) to follow.
///
/// Each imported frame is held against its producer's reuse by the one lease
/// on its version, taken by the first tick naming it, and the tick answers the
/// version each import reads, for the program to lease in place of those it
/// leased before once the tick runs; an imported slot that is all zero names
/// no frame, and the tick imports nothing for it. What the line of the
/// tick's answer says of the versions it reads is noted in `noted`.
pub(super) fn tick_of_the_delta<'delta>(
    sandbox: &GpuContextLimitedAccess,
    current: &FrameProgramOfOneEpoch,
    delta: &'delta FrameProgramDelta,
    noted: &VersionsNotedOfTheLatestTick,
) -> std::result::Result<TickOfTheDelta<'delta>, DeltaRefused> {
    let not_the_layout =
        DeltaRefused::naming_nothing(FrameProgramTickRefusal::LayoutNotTheProgramsLayout);
    let layout = &current.layout;
    let resolved = &current.resolved;
    if !delta.names_only_what_its_flags_say()
        || delta.imported.iter().any(|slot| slot.ready_or_previous > 1)
        || delta.layout_version != FRAME_PROGRAM_DELTA_LAYOUT_VERSION
        || delta.arena_bytes_used != layout.arena_bytes
    {
        return Err(not_the_layout);
    }
    let arena = delta
        .arena
        .get(..layout.arena_bytes as usize)
        .ok_or(not_the_layout)?;
    let [width, height] = delta.extent;
    let follows_an_extent = resolved.follows_an_extent();
    if !follows_an_extent && delta.extent != [0, 0] {
        return Err(DeltaRefused::naming_nothing(
            FrameProgramTickRefusal::ExtentRefused,
        ));
    }
    let values_by_pass = layout
        .values_of_the_arena(arena, resolved.passes.len())
        .map_err(|_| not_the_layout)?;
    let choices = layout
        .choices_of_the_arena(arena)
        .map_err(|_| not_the_layout)?;
    for (selector, (choice, laid_out)) in choices.iter().zip(&layout.selectors).enumerate() {
        if u32::from(*choice) >= laid_out.candidates {
            return Err(DeltaRefused::naming_the_subject(
                FrameProgramTickRefusal::SelectorChoicePastItsCandidates,
                selector,
            ));
        }
    }
    refuse_a_viewport_or_scissor_of_the_tick(resolved, &values_by_pass)?;
    let mut version_each_slot_reads = Vec::with_capacity(resolved.imports.len());
    for (import, (((_, expected), slot), brought_by_message)) in resolved
        .imports
        .iter()
        .zip(&delta.imported)
        .zip(&delta.message_that_brought_each_import)
        .enumerate()
    {
        version_each_slot_reads.push(if *slot == FrameProgramDeltaImportedSlot::NONE {
            None
        } else {
            Some(
                current
                    .imported_versions_leased
                    .version_read(sandbox, import, *slot, *brought_by_message, expected, noted)
                    .map_err(|refusal| DeltaRefused::naming_the_subject(refusal, import))?,
            )
        });
    }
    let (imported_frames, imported_frames_claimed) = resolved
        .imports
        .iter()
        .zip(&version_each_slot_reads)
        .filter_map(|((place, expected), named)| {
            named.as_ref().map(|slot| {
                (
                    resolved.imported_frame_of_a_tick(
                        *place,
                        expected,
                        &slot.read,
                        delta.writes_of_brought_frames,
                    ),
                    Arc::clone(&slot.read.lease),
                )
            })
        })
        .unzip();
    let extent_to_follow = follows_an_extent.then_some(EscalateRequestExtent { width, height });
    if extent_to_follow.is_some_and(|extent| !current.resolved.can_follow_the_extent(extent)) {
        return Err(DeltaRefused::naming_nothing(
            FrameProgramTickRefusal::ExtentRefused,
        ));
    }
    let tick = FrameProgramTick {
        frame_number: (delta.frame_number != 0).then_some(delta.frame_number),
        values_by_pass,
        enable_bits: Some(delta.pass_enabled),
        choices,
        histories_reset: delta.history_reset,
        imported_frames,
        imported_frames_claimed,
        extent_to_follow,
    };
    Ok(TickOfTheDelta {
        tick,
        version_each_slot_reads,
    })
}

/// A tick read from its delta, and the version each imported slot reads,
/// by the slot's place among the program's imports, for the program to
/// lease once the tick runs.
pub(super) struct TickOfTheDelta<'delta> {
    pub(super) tick: FrameProgramTick<'delta>,
    pub(super) version_each_slot_reads: Vec<Option<ImportedVersionReadByOneSlot>>,
}

/// Refuse a viewport and scissor among `values_by_pass` that
/// [`why_a_viewport_and_scissor_are_refused`] refuses over the render area of
/// the draw of `resolved` it is handed to, naming the pass.
fn refuse_a_viewport_or_scissor_of_the_tick(
    resolved: &FrameProgramResolved,
    values_by_pass: &[Option<PassValuesForOneTick<'_>>],
) -> std::result::Result<(), DeltaRefused> {
    for (pass, values) in values_by_pass.iter().enumerate() {
        let Some((viewport, scissor)) = values
            .as_ref()
            .and_then(PassValuesForOneTick::of_a_draw)
            .and_then(|draw| draw.viewport_and_scissor.as_ref())
        else {
            continue;
        };
        let refused = DeltaRefused::naming_the_pass(
            FrameProgramTickRefusal::ViewportOrScissorRefused,
            Some(pass),
        );
        let Some(PassKindResolvedOnce::Draw(draw)) =
            resolved.passes.get(pass).map(|resolved| &resolved.resolved)
        else {
            return Err(refused);
        };
        if let Some(why) = why_a_viewport_and_scissor_are_refused(viewport, scissor, draw.extent) {
            tracing::debug!(pass, why, "a delta's viewport and scissor are refused");
            return Err(refused);
        }
    }
    Ok(())
}
