// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame's delta sent through the program's channel, and the engine's
//! answer read back: a frame that ran, one dropped as a pass list's is, or
//! one refused, named by the declaration's own names; and the frame the
//! latest frame exported through a ring.

use std::sync::Arc;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use streamlib::sdk::context::GpuPoolSlotFrameDescriptorBody;
use streamlib::sdk::execution::continuous_schedule::beat_tick_of_the_run_in_progress;
use streamlib::sdk::iceoryx2::{
    FRAME_PROGRAM_ANSWER_NAMES_NONE, FrameProgramDelta, FrameProgramDeltaImportedSlot,
    FrameProgramPassEnableBits, FrameProgramTickAnswered, FrameProgramTickOutcome,
    FrameProgramTickRefusal,
};

use super::super::gpu_surface_handle::PythonGpuSurfaceHandle;
use super::super::kernels::order_tensor_device_writes_ahead_of_the_kernel;
use super::super::pass_list_gpu_times::FrameDroppedAtTheFramesInFlightBudget;
use super::super::pass_list_textures::{
    DeclaredTextureOfAList, ExportedThroughAPool, StandInNamed, what_a_stand_in_names,
    what_a_stand_in_names_as,
};
use super::super::submission_split::{Exchanged, SubmissionSplit, milliseconds};
use super::frame::{
    FrameAnImportRead, FrameNamedForAnImport, FramePending, FrameRan, ReadByOneImport,
};
use super::frames_named_for_one_import::FramesNamedForOneImport;
use super::handles::{DeclarationOfAProgram, PythonFrameProgramGpuTimes, extent_shifted};
use super::pixel_buffers_read::{
    TickReadingPixelBuffers, surface_ids_a_tick_may_have_read,
    surface_ids_of_the_pixel_buffers_read_after,
};
use super::{
    FrameOneExportPublished, FrameProgramDeclared, FrameProgramState, FramesTheLatestFrameExported,
    HandleOfAnExportedFrame, PassNamesOfATick, PythonFrameProgram, TICKS_WHOSE_PASS_NAMES_ARE_KEPT,
};
use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;
use crate::python_helper_scheduling_loop::{
    AFrameAnswered, note_a_picture_left_undrawn, note_the_answer_to_a_frame,
};
use crate::python_node_link_data_access::async_task_running_while_recorded;

/// How a refusal names a resource a declaration named by `named_by`: a
/// surface by its id, a texture the engine holds by its kind and name.
fn resource_named(named_by: &str) -> String {
    match what_a_stand_in_names(named_by) {
        Some(named) => named.to_string(),
        None => format!("surface {named_by}"),
    }
}

/// Why the engine refused or invalidated the tick `answered` answers, in the
/// names `declared` gives its passes, selectors, imports and resources.
pub(crate) fn why_a_tick_was_refused(
    answered: &FrameProgramTickAnswered,
    declared: &FrameProgramDeclared,
) -> String {
    let pass = || {
        (answered.refused_pass != FRAME_PROGRAM_ANSWER_NAMES_NONE)
            .then(|| declared.pass_names.get(answered.refused_pass as usize))
            .flatten()
            .map_or_else(|| "a pass".to_string(), |name| format!("pass {name:?}"))
    };
    let subject = answered.refused_subject as usize;
    let import = || {
        declared
            .import_slots
            .get(subject)
            .map_or_else(|| "an import".to_string(), |named| resource_named(named))
    };
    match answered.refusal() {
        Some(FrameProgramTickRefusal::None) | None => format!(
            "the engine refused it for reason {}, which this helper does not know",
            answered.refusal_reason
        ),
        Some(FrameProgramTickRefusal::TickAlreadyPast) => {
            "the engine was already handed this tick or a later one of the program".to_string()
        }
        Some(FrameProgramTickRefusal::NoSuchProgram) => {
            "the engine keeps no program of this helper by its number".to_string()
        }
        Some(FrameProgramTickRefusal::LayoutNotTheProgramsLayout) => {
            "its delta is not laid out as the declaration's reply laid it out".to_string()
        }
        Some(FrameProgramTickRefusal::ExtentRefused) => {
            "its extent holds no pixel where a texture or render area follows it, or names one \
             where nothing does"
                .to_string()
        }
        Some(FrameProgramTickRefusal::SelectorChoicePastItsCandidates) => format!(
            "selector {:?} chooses past its candidates",
            declared
                .selectors
                .get(subject)
                .map_or("?", |selector| selector.name.as_str())
        ),
        Some(FrameProgramTickRefusal::ImportedFrameNotPublished) => format!(
            "the frame imported for {} is published by no claim table the engine holds",
            import()
        ),
        Some(FrameProgramTickRefusal::ImportedFrameRetired) => format!(
            "the frame imported for {} was retired by its producer",
            import()
        ),
        Some(FrameProgramTickRefusal::ImportedFrameOfAnotherShape) => format!(
            "the frame imported for {} is not of the kind, format or usage its slot declares",
            import()
        ),
        Some(FrameProgramTickRefusal::ResourceReleased) => format!(
            "{} was released since the program was declared; declare it again",
            declared
                .resources_named_by
                .get(subject)
                .map_or_else(|| "a resource".to_string(), |named| resource_named(named))
        ),
        Some(FrameProgramTickRefusal::KernelReleased) => format!(
            "the kernel {} runs was released since the program was declared; declare it again",
            pass()
        ),
        Some(FrameProgramTickRefusal::RunRefused)
            if answered.refused_subject != FRAME_PROGRAM_ANSWER_NAMES_NONE =>
        {
            format!(
                "the engine could not copy the frame imported for {} into the texture its \
                 passes sample; the engine's log names why",
                import()
            )
        }
        Some(FrameProgramTickRefusal::RunRefused) => format!(
            "the engine refused to run {}; the engine's log names why",
            pass()
        ),
        Some(FrameProgramTickRefusal::ResourceNotHeld) => format!(
            "the engine could not hold {}; the engine's log names why",
            the_texture_held_under_a_name_at(declared, subject).map_or_else(
                || "a resource".to_string(),
                |named| named.as_a_refusal_names_it()
            )
        ),
        Some(FrameProgramTickRefusal::ViewportOrScissorRefused) => format!(
            "the viewport or scissor of {} holds no pixel, is not finite, names a depth outside \
             [0, 1], or reaches past its render area",
            pass()
        ),
        Some(FrameProgramTickRefusal::ImportedSlotNamesNoFrame) => format!(
            "{} reads {}, and this frame names no frame for it; a frame imports one with \
             `import_frame`",
            pass(),
            import()
        ),
    }
}

/// What the declaration named the resource at `place` by, where it is a
/// texture the engine holds under a name.
fn the_texture_held_under_a_name_at(
    declared: &FrameProgramDeclared,
    place: usize,
) -> Option<StandInNamed<'_>> {
    declared
        .resources_named_by
        .get(place)
        .and_then(|named| what_a_stand_in_names_as(named))
}

/// The name the declaration gave the texture the engine could not hold for
/// the tick `answered` answers, where that refused it.
fn the_resource_a_refusal_names<'declared>(
    answered: &FrameProgramTickAnswered,
    declared: &'declared FrameProgramDeclared,
) -> Option<&'declared str> {
    if answered.outcome() != Some(FrameProgramTickOutcome::Refused)
        || answered.refusal() != Some(FrameProgramTickRefusal::ResourceNotHeld)
    {
        return None;
    }
    the_texture_held_under_a_name_at(declared, answered.refused_subject as usize)
        .map(|named| named.name())
}

/// What each of `import_slots` read in the tick `answered` answers, which named
/// `imported`, each frame by the surface id it was named by, as
/// `frames_named_for_each_import` holds it; a frame nobody named is logged.
///
/// The id comes from the naming rather than from the claim table row the answer
/// carries: the row may be leased to another slot since, and is in no table
/// this helper holds for a frame it acquired itself.
fn read_by_each_import(
    answered: &FrameProgramTickAnswered,
    imported: Vec<Option<FrameNamedForAnImport>>,
    import_slots: &[String],
    frames_named_for_each_import: &mut [FramesNamedForOneImport],
) -> Vec<ReadByOneImport> {
    import_slots
        .iter()
        .zip(frames_named_for_each_import)
        .zip(imported)
        .zip(&answered.imports_read)
        .map(|(((import, named), named_this_tick), read)| {
            if let Some(this_frame) = named_this_tick {
                named.note_named(this_frame);
            }
            let read = if read.names_the_same_frame_as(&FrameProgramDeltaImportedSlot::NONE) {
                FrameAnImportRead::NoFrame
            } else if let Some(surface_id) = named.surface_id_of_the_frame_read(read) {
                FrameAnImportRead::Named { surface_id }
            } else {
                tracing::error!(
                    tick = answered.tick,
                    import = resource_named(import),
                    pool = format!("{:032x}", u128::from_be_bytes(read.pool)),
                    slot = read.slot,
                    generation = read.generation,
                    "an import of a frame program read a frame this node never named"
                );
                FrameAnImportRead::NamedByNobody(*read)
            };
            ReadByOneImport {
                import: import.clone(),
                read,
            }
        })
        .collect()
}

/// Whether the tick `answered` answers left something undrawn: it was dropped,
/// or an import read an earlier frame than the one `imported` names for it.
fn left_a_picture_undrawn(
    answered: &FrameProgramTickAnswered,
    imported: &[Option<FrameNamedForAnImport>],
) -> bool {
    match answered.outcome() {
        Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed) => imported
            .iter()
            .zip(&answered.imports_read)
            .filter_map(|(named, read)| named.as_ref().map(|named| (named, read)))
            .any(|(named, read)| !named.in_the_delta.names_the_same_frame_as(read)),
        Some(
            FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget
            | FrameProgramTickOutcome::EveryOutputSlotHeld,
        ) => true,
        _ => false,
    }
}

/// Note the frames `imported` names for each imported slot in
/// `frames_named_for_each_import`: the engine may have run the tick naming
/// them, and a later one read one of them.
fn note_the_frames_of_a_tick_never_answered(
    imported: Vec<Option<FrameNamedForAnImport>>,
    frames_named_for_each_import: &mut [FramesNamedForOneImport],
) {
    for (named, frame) in frames_named_for_each_import.iter_mut().zip(imported) {
        if let Some(frame) = frame {
            named.note_named_in_a_tick_never_answered(frame);
        }
    }
}

impl PythonFrameProgram {
    /// Keep `arena`, which no frame holds any more, for the next frame to
    /// copy the held arena into.
    pub(super) fn keep_a_spare_arena(&self, arena: Vec<u8>) {
        self.state.lock().spare_arena = arena;
    }

    /// Send `pending` as the delta of the program's next tick and read back
    /// the engine's answer: a frame that ran answers what it took; one
    /// dropped raises `FrameDroppedAtTheFramesInFlightBudget`; one refused,
    /// stale or invalidated raises `FrameProgramRefused`. A frame that ran
    /// or was dropped leaves its values for the next frame; the GPU times an
    /// answer carries are handed over by the first frame that runs from it
    /// on. The pixel buffers an answer names the GPU reading after it are noted
    /// for a CPU write of one to wait for, whatever became of the declaration
    /// meanwhile. Every write a tensor library made to a surface the program
    /// binds, or a selector of it can choose, is ordered ahead of the tick
    /// first, as a pass list orders it ahead of its run.
    pub(super) fn run_a_frame(
        &self,
        python: Python<'_>,
        pending: FramePending,
    ) -> PyResult<FrameRan> {
        let frame_number = crate::python_helper_scheduling_loop::the_frame_this_helper_runs()
            .map_or(0, std::num::NonZeroU64::get);
        let beat_tick = beat_tick_of_the_run_in_progress();
        let (
            channel,
            delta,
            tick,
            bound_surface_handles,
            resources_named_by,
            import_slots,
            frames_named_for_each_import,
        ) = {
            let mut state = self.state.lock();
            let Some(declared) = state
                .declared
                .as_ref()
                .filter(|declared| declared.declared_in == pending.declared_in)
            else {
                drop(state);
                self.keep_a_spare_arena(pending.held.arena);
                return Err(self.refused(
                    "it was declared again since this frame opened; open the next frame for the \
                     new declaration",
                ));
            };
            let replied = &declared.replied;
            let delta = DeltaOfAFrame {
                program_id: replied.program_id,
                epoch: replied.epoch,
                layout_version: replied.layout_version,
                frame_number,
                beat_tick,
                extent: if declared.follows_an_extent {
                    pending.held.extent
                } else {
                    [0, 0]
                },
                enabled: pending.held.enabled,
                history_reset: pending.history_reset,
            };
            let bound_surface_handles = Arc::clone(&declared.handles_each_frame_orders);
            let channel = Arc::clone(&declared.channel);
            let pass_names = Arc::clone(&declared.pass_names);
            let resources_named_by = Arc::clone(&declared.resources_named_by);
            let import_slots = Arc::clone(&declared.import_slots);
            let frames_named_for_each_import = Arc::clone(&declared.frames_named_for_each_import);
            state.ticks += 1;
            let tick = state.ticks;
            state
                .pass_names_of_recent_ticks
                .push_back(PassNamesOfATick { tick, pass_names });
            while state.pass_names_of_recent_ticks.len() > TICKS_WHOSE_PASS_NAMES_ARE_KEPT {
                state.pass_names_of_recent_ticks.pop_front();
            }
            (
                channel,
                delta,
                tick,
                bound_surface_handles,
                resources_named_by,
                import_slots,
                frames_named_for_each_import,
            )
        };
        order_tensor_device_writes_ahead_of_the_kernel(python, &bound_surface_handles)?;
        let (arena, imported) = (&pending.held.arena, &pending.imported);
        // Asked as the tick is sent: this node may have written a frame since it
        // named it.
        let exchange_client = self.exchange_client()?;
        let async_task = async_task_running_while_recorded(python);
        let ran = Exchanged::around(|| {
            python.detach(|| {
                channel.run_a_tick(async_task, |written| {
                    delta.write_into(written, tick, arena, imported);
                    name_what_each_import_holds(written, imported, exchange_client);
                })
            })
        });
        // A run may be refused after its submission, as by a wait that runs
        // out, and its answer then names no pixel buffer the GPU still reads.
        let may_read_what_no_answer_names = match &ran {
            Ok((answered, _)) => answered.refusal() == Some(FrameProgramTickRefusal::RunRefused),
            Err(_) => true,
        };
        if may_read_what_no_answer_names {
            self.exchange_client()?
                .note_the_surfaces_of_a_tick_no_answer_named_the_reads_of(
                    surface_ids_a_tick_may_have_read(
                        &resources_named_by,
                        &import_slots,
                        &pending.imported,
                        &frames_named_for_each_import.lock(),
                    ),
                );
        }
        let (answered, exchanged) = match ran {
            Ok(ran) => ran,
            Err(failure) => {
                note_the_frames_of_a_tick_never_answered(
                    pending.imported,
                    &mut frames_named_for_each_import.lock(),
                );
                return Err(self.refused(format_args!("tick {tick} was not answered: {failure}")));
            }
        };
        note_the_answer_to_a_frame(match answered.outcome() {
            Some(FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget) => {
                AFrameAnswered::DroppedForWantOfRoom
            }
            _ => AFrameAnswered::WithFramesInFlight(answered.frames_in_flight),
        });
        if left_a_picture_undrawn(&answered, &pending.imported) {
            note_a_picture_left_undrawn();
        }
        let (read_by_each_import, pixel_buffers_read) = {
            let mut frames_named_for_each_import = frames_named_for_each_import.lock();
            let read_by_each_import = match answered.outcome() {
                Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed) => {
                    read_by_each_import(
                        &answered,
                        pending.imported,
                        &import_slots,
                        &mut frames_named_for_each_import,
                    )
                }
                _ => Vec::new(),
            };
            let pixel_buffers_read = surface_ids_of_the_pixel_buffers_read_after(
                &answered,
                &resources_named_by,
                &read_by_each_import,
                &frames_named_for_each_import,
            );
            (read_by_each_import, pixel_buffers_read)
        };
        let mut state = self.state.lock();
        let latest_completed_batch = state.latest_batch_found_complete_by(&answered);
        if !pixel_buffers_read.is_empty() {
            state.keep_a_tick_reading_pixel_buffers(TickReadingPixelBuffers {
                tick,
                batch_number: answered.batch_number,
            });
        }
        self.exchange_client()?
            .note_the_pixel_buffers_a_tick_reads_after_its_answer(
                answered.batch_number,
                latest_completed_batch,
                pixel_buffers_read,
            );
        let FrameProgramState {
            declared,
            pass_names_of_recent_ticks,
            latest_exported,
            spare_arena,
            gpu_times_kept_for_the_next_frame_that_runs,
            ..
        } = &mut *state;
        gpu_times_kept_for_the_next_frame_that_runs
            .extend(gpu_times_named(&answered, pass_names_of_recent_ticks));
        let Some(declared) = declared
            .as_mut()
            .filter(|declared| declared.declared_in == pending.declared_in)
        else {
            *spare_arena = pending.held.arena;
            return Err(self.refused(format_args!("it was declared again while tick {tick} ran")));
        };
        let ran_or_dropped = matches!(
            answered.outcome(),
            Some(
                FrameProgramTickOutcome::Submitted
                    | FrameProgramTickOutcome::Completed
                    | FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget
                    | FrameProgramTickOutcome::EveryOutputSlotHeld
            )
        );
        *spare_arena = if ran_or_dropped {
            std::mem::replace(&mut declared.held, pending.held).arena
        } else {
            pending.held.arena
        };
        match answered.outcome() {
            Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed) => {
                *latest_exported = FramesTheLatestFrameExported {
                    tick,
                    extent: declared.held.extent,
                    frames: answered
                        .exported_frames()
                        .iter()
                        .map(|exported| FrameOneExportPublished {
                            export: exported.export_index,
                            frame: exported.gpu_pool_slot_frame(),
                        })
                        .collect(),
                    handles: Vec::new(),
                };
                Ok(FrameRan {
                    tick,
                    batch_number: answered.batch_number,
                    gpu_times_of_completed_ticks: std::mem::take(
                        gpu_times_kept_for_the_next_frame_that_runs,
                    ),
                    bytes_the_engine_read_from_this_helper: answered
                        .bytes_read_from_the_helpers_sockets,
                    bytes_of_the_requests_the_engine_read_from_this_helper: answered
                        .bytes_of_requests_read_from_the_helpers_sockets,
                    host_waits_on_gpu_work_ms: milliseconds(answered.host_waits_on_gpu_work_ns),
                    host_waits_on_gpu_work_in_the_submission_ms: milliseconds(
                        answered.host_waits_on_gpu_work_in_the_submission_ns,
                    ),
                    frames_in_flight: answered.frames_in_flight,
                    read_by_each_import,
                    split: SubmissionSplit {
                        cpu_ms_through_the_submit: Some(milliseconds(
                            answered.cpu_ns_through_the_submit,
                        )),
                        gpu_wait_ms: Some(milliseconds(answered.gpu_wait_ns)),
                        binding_resolution_ms: Some(milliseconds(answered.binding_resolution_ns)),
                        parent_decode_ms: Some(milliseconds(answered.decode_ns)),
                        parent_handled_ms: Some(milliseconds(answered.handled_ns)),
                        exchanged: Some(exchanged),
                    },
                })
            }
            Some(
                dropped @ (FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget
                | FrameProgramTickOutcome::EveryOutputSlotHeld),
            ) => {
                let why = if dropped == FrameProgramTickOutcome::EveryOutputSlotHeld {
                    "every slot of a ring it exports through is held by a consumer"
                } else {
                    "its project already has its budget of frames on the GPU"
                };
                Err(FrameDroppedAtTheFramesInFlightBudget::new_err(format!(
                    "tick {tick} of frame program {:?} was dropped: {why}",
                    self.name
                )))
            }
            refused => {
                let why = match refused {
                    Some(FrameProgramTickOutcome::StaleEpoch) => format!(
                        "tick {tick} named declaration {}, and the engine's latest is {}",
                        answered.epoch, answered.current_epoch
                    ),
                    Some(FrameProgramTickOutcome::Invalidated) => format!(
                        "tick {tick} was refused: the program runs no more: {}",
                        why_a_tick_was_refused(&answered, declared)
                    ),
                    Some(FrameProgramTickOutcome::Refused) => format!(
                        "tick {tick} was refused: {}",
                        why_a_tick_was_refused(&answered, declared)
                    ),
                    _ => format!(
                        "tick {tick} was answered with outcome {}, which this helper does not \
                         know",
                        answered.outcome
                    ),
                };
                Err(self.refused_naming_a_resource(
                    python,
                    why,
                    the_resource_a_refusal_names(&answered, declared),
                ))
            }
        }
    }

    /// The handle of the frame the latest frame exported through the ring of
    /// `output_pool_key`, of the extent that frame ran at: made the first
    /// time it is asked for, and again once closed. The state's lock is let
    /// go while the pool's claim table is handed over and the handle made;
    /// a handle made while a later frame ran, or a declaration again, is
    /// answered and not kept.
    pub(super) fn frame_the_latest_frame_exported(
        &self,
        python: Python<'_>,
        output_pool_key: &str,
    ) -> PyResult<Py<PythonGpuSurfaceHandle>> {
        let exchange_client = Arc::clone(self.exchange_client()?);
        let ExportToName {
            frame,
            exported_as,
            exported_through,
            named_in,
        } = {
            let mut state = self.state.lock();
            let FrameProgramState {
                declared,
                latest_exported,
                ..
            } = &mut *state;
            latest_exported
                .handles
                .retain(|made| !made.handle.get().is_closed());
            if let Some(made) = latest_exported
                .handles
                .iter()
                .find(|made| made.output_pool_key == output_pool_key)
            {
                return Ok(made.handle.clone_ref(python));
            }
            let declared = declared.as_ref().ok_or_else(|| {
                PyRuntimeError::new_err(
                    "this frame program is not declared, so it exported nothing",
                )
            })?;
            self.export_to_name(declared, latest_exported, output_pool_key)?
        };
        if frame.pool == [0; 16] {
            return Err(self.refused(format_args!(
                "the frame its latest frame exported through the ring of pool \
                 {output_pool_key:?} is covered by no claim table, so this helper cannot name it"
            )));
        }
        let published_frame_id = python
            .detach(|| {
                #[cfg(test)]
                self.while_the_next_export_is_named.run_taken();
                exchange_client.published_frame_id_of_a_frame_a_tick_exported(frame)
            })
            .map_err(|refusal| self.refused(refusal))?;
        let reply = PyDict::new(python);
        reply.set_item("handle_id", &published_frame_id)?;
        let handle = Py::new(
            python,
            super::super::gpu_context::handle_of_a_frame_a_list_exported(
                &exchange_client,
                python,
                &exported_as,
                &exported_through,
                reply.as_any(),
            )?,
        )?;
        let mut state = self.state.lock();
        let still_the_latest = state
            .declared
            .as_ref()
            .is_some_and(|declared| declared.declared_in == named_in.declared_in)
            && state.latest_exported.tick == named_in.tick;
        if still_the_latest {
            state.latest_exported.handles.push(HandleOfAnExportedFrame {
                output_pool_key: output_pool_key.to_string(),
                handle: handle.clone_ref(python),
            });
        }
        Ok(handle)
    }

    /// The frame the latest frame of `declared`, as `latest_exported` holds
    /// it, exported through the ring of `output_pool_key`, and what its
    /// handle is made of; refused for a ring it exported nothing through.
    fn export_to_name(
        &self,
        declared: &FrameProgramDeclared,
        latest_exported: &FramesTheLatestFrameExported,
        output_pool_key: &str,
    ) -> PyResult<ExportToName> {
        latest_exported
            .frames
            .iter()
            .find_map(|published| {
                let named_by = declared.resources_named_by.get(published.export as usize)?;
                let held = declared.held_by_the_engine.iter().find(|held| {
                    held.stand_in == *named_by
                        && held
                            .exported_through
                            .as_ref()
                            .is_some_and(|through| through.output_pool_key == output_pool_key)
                })?;
                let exported_through = held.exported_through.clone()?;
                let (width, height) = declared
                    .textures_following_the_extent
                    .iter()
                    .find(|(stand_in, _)| *stand_in == held.stand_in)
                    .map_or((held.declared.width, held.declared.height), |(_, shift)| {
                        let [width, height] = latest_exported.extent;
                        extent_shifted((width, height), *shift)
                    });
                Some(ExportToName {
                    frame: published.frame,
                    exported_as: DeclaredTextureOfAList {
                        width,
                        height,
                        ..held.declared.clone()
                    },
                    exported_through,
                    named_in: ExportNamedIn {
                        declared_in: declared.declared_in,
                        tick: latest_exported.tick,
                    },
                })
            })
            .ok_or_else(|| {
                PyRuntimeError::new_err(format!(
                    "frame program {:?} exported nothing through the ring of pool \
                     {output_pool_key:?} in its latest frame; it exports through a ring its \
                     declaration passed to `export` once a frame of that declaration has run",
                    self.name
                ))
            })
    }
}

/// The declaration and tick of the latest frame an export was named in.
struct ExportNamedIn {
    declared_in: DeclarationOfAProgram,
    tick: u64,
}

/// One frame an export published, as its handle is made: the frame, the
/// extent, format and usage it is of, the ring it went through, and the
/// frame it was named in.
struct ExportToName {
    frame: GpuPoolSlotFrameDescriptorBody,
    exported_as: DeclaredTextureOfAList,
    exported_through: ExportedThroughAPool,
    named_in: ExportNamedIn,
}

/// The GPU times `answered` carries, grouped by tick, each pass named as the
/// declaration that tick ran names it.
fn gpu_times_named(
    answered: &FrameProgramTickAnswered,
    pass_names_of_recent_ticks: &std::collections::VecDeque<PassNamesOfATick>,
) -> Vec<PythonFrameProgramGpuTimes> {
    answered
        .gpu_times_carried()
        .chunk_by(|earlier, later| earlier.tick == later.tick)
        .filter_map(|of_one_tick| {
            let [first, ..] = of_one_tick else {
                return None;
            };
            let mut grouped = PythonFrameProgramGpuTimes {
                tick: first.tick,
                gpu_time_of_each_pass: Vec::new(),
                passes_without_a_time: 0,
                gpu_execution_ms: None,
            };
            let pass_names = pass_names_of_recent_ticks
                .iter()
                .find(|named| named.tick == grouped.tick)
                .map(|named| &named.pass_names);
            for time in of_one_tick {
                if time.is_of_the_whole_tick() {
                    grouped.gpu_execution_ms = Some(milliseconds(time.gpu_ns));
                    grouped.passes_without_a_time = time.passes_left_out;
                    continue;
                }
                let name = pass_names
                    .and_then(|names| names.get(usize::from(time.pass)))
                    .map_or_else(|| format!("pass {}", time.pass), |name| name.to_string());
                grouped
                    .gpu_time_of_each_pass
                    .push((name, milliseconds(time.gpu_ns)));
            }
            Some(grouped)
        })
        .collect()
}

/// Name in `delta` the message that brought each frame `imported` names, and how
/// often this helper wrote such a frame: by them the engine knows which frames
/// hold what it copied before.
fn name_what_each_import_holds(
    delta: &mut FrameProgramDelta,
    imported: &[Option<FrameNamedForAnImport>],
    exchange_client: &HelperProcessGpuExchangeClient,
) {
    delta.writes_of_brought_frames = exchange_client.writes_of_brought_frames();
    for (message, named) in delta
        .message_that_brought_each_import
        .iter_mut()
        .zip(imported)
    {
        *message = named
            .as_ref()
            .and_then(|named| exchange_client.number_of_the_message_that_brought(&named.surface_id))
            .unwrap_or(0);
    }
}

/// Everything one frame's delta carries beside its tick's number, its arena
/// and its imported frames.
pub(crate) struct DeltaOfAFrame {
    pub(crate) program_id: u64,
    pub(crate) epoch: u32,
    pub(crate) layout_version: u32,
    pub(crate) frame_number: u64,
    /// The tick of the project's beat the frame's run is on; `None` for a run
    /// on none.
    pub(crate) beat_tick: Option<i64>,
    pub(crate) extent: [u32; 2],
    pub(crate) enabled: FrameProgramPassEnableBits,
    pub(crate) history_reset: u64,
}

impl DeltaOfAFrame {
    /// Write this delta as tick `tick`, of `arena` and of the frames
    /// `imported` names, into `delta`, every field of which is zero: a slot
    /// `imported` names no frame for is left all zero, which imports nothing.
    pub(crate) fn write_into(
        &self,
        delta: &mut FrameProgramDelta,
        tick: u64,
        arena: &[u8],
        imported: &[Option<FrameNamedForAnImport>],
    ) {
        delta.program_id = self.program_id;
        delta.epoch = self.epoch;
        delta.layout_version = self.layout_version;
        delta.tick = tick;
        delta.frame_number = self.frame_number;
        delta.name_the_beat_tick(self.beat_tick);
        delta.extent = self.extent;
        delta.arena_bytes_used = u32::try_from(arena.len()).unwrap_or(u32::MAX);
        delta.pass_enabled = self.enabled;
        delta.history_reset = self.history_reset;
        for (slot, named) in delta.imported.iter_mut().zip(imported) {
            if let Some(named) = named {
                *slot = named.in_the_delta;
            }
        }
        if let Some(written) = delta.arena.get_mut(..arena.len()) {
            written.copy_from_slice(arena);
        }
    }
}
