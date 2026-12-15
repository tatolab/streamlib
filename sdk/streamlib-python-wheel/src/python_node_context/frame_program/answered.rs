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
use streamlib::sdk::iceoryx2::{
    FRAME_PROGRAM_ANSWER_NAMES_NONE, FrameProgramDelta, FrameProgramDeltaImportedSlot,
    FrameProgramPassEnableBits, FrameProgramTickAnswered, FrameProgramTickOutcome,
    FrameProgramTickRefusal,
};

use super::super::gpu_surface_handle::PythonGpuSurfaceHandle;
use super::super::kernels::order_tensor_device_writes_ahead_of_the_kernel;
use super::super::pass_list_gpu_times::FrameDroppedAtTheFramesInFlightBudget;
use super::super::pass_list_textures::{
    DeclaredTextureOfAList, ExportedThroughAPool, what_a_stand_in_names,
};
use super::frame::{FramePending, FrameRan};
use super::handles::{DeclarationOfAProgram, PythonFrameProgramGpuTimes, extent_shifted};
use super::{
    FrameOneExportPublished, FrameProgramDeclared, FrameProgramState, FramesTheLatestFrameExported,
    HandleOfAnExportedFrame, PassNamesOfATick, PythonFrameProgram, TICKS_WHOSE_PASS_NAMES_ARE_KEPT,
};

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
        Some(FrameProgramTickRefusal::RunRefused) => format!(
            "the engine refused to run {}; the engine's log names why",
            pass()
        ),
        Some(FrameProgramTickRefusal::ViewportOrScissorRefused) => format!(
            "the viewport or scissor of {} holds no pixel, is not finite, names a depth outside \
             [0, 1], or reaches past its render area",
            pass()
        ),
    }
}

/// `nanoseconds` in milliseconds.
fn milliseconds(nanoseconds: u64) -> f64 {
    nanoseconds as f64 / 1_000_000.0
}

impl PythonFrameProgram {
    /// Run `run` while the next export a test asks for is named, with the
    /// program's state let go.
    #[cfg(test)]
    pub(crate) fn run_while_the_next_export_is_named(&self, run: Box<dyn FnOnce() + Send>) {
        *self.while_the_next_export_is_named.lock() = Some(run);
    }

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
    /// on. Every write a tensor library made to a surface the program binds,
    /// or a selector of it can choose, is ordered ahead of the tick first, as
    /// a pass list orders it ahead of its run.
    pub(super) fn run_a_frame(
        &self,
        python: Python<'_>,
        pending: FramePending,
    ) -> PyResult<FrameRan> {
        let frame_number = crate::python_helper_scheduling_loop::the_frame_this_helper_runs()
            .map_or(0, std::num::NonZeroU64::get);
        let (channel, delta, tick, bound_surface_handles) = {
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
            if let Some(slot) = pending.imported.iter().position(Option::is_none) {
                let import = declared
                    .import_slots
                    .get(slot)
                    .map_or_else(|| "an import".to_string(), |named| resource_named(named));
                return Err(self.refused(format_args!(
                    "this frame names no frame for {import}; each frame imports one with \
                     `import_frame`"
                )));
            }
            let replied = &declared.replied;
            let delta = DeltaOfAFrame {
                program_id: replied.program_id,
                epoch: replied.epoch,
                layout_version: replied.layout_version,
                frame_number,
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
            state.ticks += 1;
            let tick = state.ticks;
            state
                .pass_names_of_recent_ticks
                .push_back(PassNamesOfATick { tick, pass_names });
            while state.pass_names_of_recent_ticks.len() > TICKS_WHOSE_PASS_NAMES_ARE_KEPT {
                state.pass_names_of_recent_ticks.pop_front();
            }
            (channel, delta, tick, bound_surface_handles)
        };
        order_tensor_device_writes_ahead_of_the_kernel(python, &bound_surface_handles)?;
        let (arena, imported) = (&pending.held.arena, &pending.imported);
        let answered = python
            .detach(|| {
                channel.run_a_tick(|written| delta.write_into(written, tick, arena, imported))
            })
            .map_err(|failure| self.refused(format_args!("tick {tick} did not run: {failure}")))?;
        let mut state = self.state.lock();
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
                    cpu_ms_through_the_submit: milliseconds(answered.cpu_ns_through_the_submit),
                    gpu_wait_ms: milliseconds(answered.gpu_wait_ns),
                    binding_resolution_ms: milliseconds(answered.binding_resolution_ns),
                    bytes_the_engine_read_from_this_helper: answered
                        .bytes_read_from_the_helpers_socket,
                })
            }
            Some(
                dropped @ (FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget
                | FrameProgramTickOutcome::EveryOutputSlotHeld),
            ) => {
                let why = if dropped == FrameProgramTickOutcome::EveryOutputSlotHeld {
                    "every slot of a ring it exports through is held by a consumer"
                } else {
                    "the node already has its project's budget of frames on the GPU"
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
                Err(self.refused(why))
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
                {
                    let run_while_named = self.while_the_next_export_is_named.lock().take();
                    if let Some(run) = run_while_named {
                        run();
                    }
                }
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
    let mut grouped: Vec<PythonFrameProgramGpuTimes> = Vec::new();
    for time in answered.gpu_times_carried() {
        let name = pass_names_of_recent_ticks
            .iter()
            .find(|named| named.tick == time.tick)
            .and_then(|named| named.pass_names.get(usize::from(time.pass)))
            .map_or_else(|| format!("pass {}", time.pass), |name| name.to_string());
        let entry = (name, milliseconds(time.gpu_ns));
        match grouped.last_mut().filter(|last| last.tick == time.tick) {
            Some(last) => last.gpu_time_of_each_pass.push(entry),
            None => grouped.push(PythonFrameProgramGpuTimes {
                tick: time.tick,
                gpu_time_of_each_pass: vec![entry],
            }),
        }
    }
    grouped
}

/// Everything one frame's delta carries beside its tick's number, its arena
/// and its imported frames.
pub(crate) struct DeltaOfAFrame {
    pub(crate) program_id: u64,
    pub(crate) epoch: u32,
    pub(crate) layout_version: u32,
    pub(crate) frame_number: u64,
    pub(crate) extent: [u32; 2],
    pub(crate) enabled: FrameProgramPassEnableBits,
    pub(crate) history_reset: u64,
}

impl DeltaOfAFrame {
    /// Write this delta as tick `tick`, of `arena` and of the frames
    /// `imported` names, into `delta`, every field of which is zero.
    pub(crate) fn write_into(
        &self,
        delta: &mut FrameProgramDelta,
        tick: u64,
        arena: &[u8],
        imported: &[Option<FrameProgramDeltaImportedSlot>],
    ) {
        delta.program_id = self.program_id;
        delta.epoch = self.epoch;
        delta.layout_version = self.layout_version;
        delta.tick = tick;
        delta.frame_number = self.frame_number;
        delta.extent = self.extent;
        delta.arena_bytes_used = u32::try_from(arena.len()).unwrap_or(u32::MAX);
        delta.pass_enabled = self.enabled;
        delta.history_reset = self.history_reset;
        for (slot, imported) in delta.imported.iter_mut().zip(imported.iter().flatten()) {
            *slot = *imported;
        }
        if let Some(written) = delta.arena.get_mut(..arena.len()) {
            written.copy_from_slice(arena);
        }
    }
}
