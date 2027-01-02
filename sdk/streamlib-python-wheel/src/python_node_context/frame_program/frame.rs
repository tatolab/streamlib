// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One frame of a retained program: the values, extent, enable flags,
//! selector choices, history resets and imported frames it sets, each set
//! into the frame's copy of the arena and values the frame before left, at
//! the places the declaration's reply laid out, which its delta carries once
//! the scope is left; and the engine's answer.

use parking_lot::Mutex;
use pyo3::exceptions::{PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use streamlib::sdk::execution::continuous_schedule::{
    TickOfARun, WhatTheTickCounts, tick_of_the_run_in_progress,
};
use streamlib::sdk::iceoryx2::{
    FrameProgramArenaValue, FrameProgramDeltaImportedSlot, FrameProgramDrawCounts,
    FrameProgramGroupCount, FrameProgramViewportScissor,
};
use streamlib_gpu_frame_import_client::BeatOfTheMessageThatBroughtAFrame;

use super::super::kernels::bound_surface_id;
use super::super::left_by_a_propagating_exception;
use super::super::pass_list_textures::PythonPassListTexture;
use super::super::submission_split::SubmissionSplit;
use super::handles::{
    DeclarationOfAProgram, PerFrameValueKind, PythonFrameProgramGpuTimes,
    PythonFrameProgramSelector, PythonFrameProgramValue,
};
use super::{
    FrameProgramDeclared, FrameProgramState, FrameProgramValuesHeld, PlaceInTheArena,
    PythonFrameProgram,
};

/// What a frame sets, from the values the frame before left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FramePending {
    pub(crate) declared_in: DeclarationOfAProgram,
    pub(crate) held: FrameProgramValuesHeld,
    pub(crate) history_reset: u64,
    pub(crate) imported: Vec<Option<FrameNamedForAnImport>>,
}

/// The frame a node named for one imported slot: as the delta carries it, and
/// by the surface id the node knows it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FrameNamedForAnImport {
    pub(crate) in_the_delta: FrameProgramDeltaImportedSlot,
    pub(crate) surface_id: String,
}

/// What the engine answered a frame that ran.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FrameRan {
    pub(crate) tick: u64,
    pub(crate) batch_number: u64,
    pub(crate) gpu_times_of_completed_ticks: Vec<PythonFrameProgramGpuTimes>,
    pub(crate) bytes_the_engine_read_from_this_helper: u64,
    pub(crate) bytes_of_the_requests_the_engine_read_from_this_helper: u64,
    pub(crate) host_waits_on_gpu_work_ms: f64,
    pub(crate) host_waits_on_gpu_work_in_the_submission_ms: f64,
    pub(crate) frames_in_flight: u32,
    /// What each imported slot of the declaration read, in the delta's order.
    pub(crate) read_by_each_import: Vec<ReadByOneImport>,
    /// Where the frame's submission spent its time, as a pass list's does.
    pub(crate) split: SubmissionSplit,
}

/// What one imported slot read in a frame that ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReadByOneImport {
    /// The stand-in the declaration names the import by.
    pub(crate) import: String,
    pub(crate) read: FrameAnImportRead,
}

/// The frame an answer names for one imported slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FrameAnImportRead {
    /// None: the frame named none for the slot.
    NoFrame,
    /// One the node named by this surface id.
    Named { surface_id: String },
    /// One the node named in no frame of the declaration.
    NamedByNobody(FrameProgramDeltaImportedSlot),
}

/// Where one frame stands: what it sets while its scope is open, whether
/// it was entered, and what the engine answered once it ran.
#[derive(Default)]
struct WhereTheFrameStands {
    pending: Option<FramePending>,
    entered: bool,
    /// When the scope was entered, for how long the frame took to set.
    entered_at: Option<std::time::Instant>,
    ran: Option<FrameRan>,
}

/// Marks a program's frame left as it drops: the program's next frame may
/// open.
struct TheFrameLeft<'program> {
    program: &'program PythonFrameProgram,
}

impl Drop for TheFrameLeft<'_> {
    fn drop(&mut self) {
        self.program.state.lock().a_frame_is_open = false;
    }
}

/// One frame of a frame program: set its values in the scope, and leaving it
/// sends them to the engine in shared memory and waits for its answer. A
/// value, the extent, an enable flag or a selector's choice the frame does
/// not set holds what the frame before left; a history reset and an
/// imported frame hold for this frame alone. Leaving it by a raise sends
/// nothing. One frame of a program is open at a time. A frame past the
/// project's budget of frames in flight, or whose export finds every slot
/// of its ring held, raises `FrameDroppedAtTheFramesInFlightBudget`; a
/// frame the engine refuses raises `FrameProgramRefused`, naming why.
#[pyclass(name = "FrameProgramFrame", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonFrameProgramFrame {
    program: Py<PythonFrameProgram>,
    stands: Mutex<WhereTheFrameStands>,
}

impl Drop for PythonFrameProgramFrame {
    /// A frame entered and never left lets the program's next frame open.
    fn drop(&mut self) {
        if self.stands.get_mut().pending.take().is_some() {
            self.program.get().state.lock().a_frame_is_open = false;
        }
    }
}

impl PythonFrameProgramFrame {
    pub(super) fn of(program: Py<PythonFrameProgram>) -> Self {
        Self {
            program,
            stands: Mutex::default(),
        }
    }

    /// What `read` reads of the engine's answer, once the frame ran.
    fn ran<Read>(&self, read: impl FnOnce(&FrameRan) -> Read) -> Option<Read> {
        self.stands.lock().ran.as_ref().map(read)
    }

    /// Change what this frame sets through `change`, handed the
    /// declaration it runs; refused outside the scope.
    fn setting<Answer>(
        &self,
        change: impl FnOnce(&FrameProgramDeclared, &mut FramePending) -> PyResult<Answer>,
    ) -> PyResult<Answer> {
        let mut stands = self.stands.lock();
        let Some(pending) = stands.pending.as_mut() else {
            return Err(PyRuntimeError::new_err(
                "this frame is set only inside its scope: `with program.frame() as frame:`",
            ));
        };
        let program = self.program.get();
        let program_state = program.state.lock();
        let Some(declared) = program_state
            .declared
            .as_ref()
            .filter(|declared| declared.declared_in == pending.declared_in)
        else {
            return Err(program.refused(
                "it was declared again since this frame opened; open the next frame for the new \
                 declaration",
            ));
        };
        change(declared, pending)
    }

    /// The places of `value` this frame writes, refused for a value of
    /// another declaration or kind, for bytes of another size than the
    /// value declared, and for a value whose places are not each of `size`
    /// bytes; nothing is written before every place is checked.
    fn places_of<'declared>(
        declared: &'declared FrameProgramDeclared,
        value: &PythonFrameProgramValue,
        kind: PerFrameValueKind,
        size: usize,
    ) -> PyResult<&'declared [PlaceInTheArena]> {
        if value.declared_in != declared.declared_in {
            return Err(PyValueError::new_err(format!(
                "per-frame value {:?} belongs to another declaration than this frame runs",
                value.name
            )));
        }
        if value.kind != kind {
            return Err(PyValueError::new_err(format!(
                "per-frame value {:?} holds {}; set it with `{}`",
                value.name,
                value.kind.named(),
                value.kind.set_by()
            )));
        }
        if kind == PerFrameValueKind::Bytes && value.initial.len() != size {
            return Err(PyValueError::new_err(format!(
                "per-frame value {:?} is {} bytes, not {size}",
                value.name,
                value.initial.len()
            )));
        }
        let places = declared
            .value_places
            .get(value.index)
            .map_or(&[][..], Vec::as_slice);
        if let Some(place) = places.iter().find(|place| place.size as usize != size) {
            return Err(PyValueError::new_err(format!(
                "per-frame value {:?} is {} bytes, not {size}",
                value.name, place.size
            )));
        }
        Ok(places)
    }

    /// Write `bytes` at each place of `value`.
    fn write_the_bytes(&self, value: &PythonFrameProgramValue, bytes: &[u8]) -> PyResult<()> {
        self.setting(|declared, pending| {
            for place in Self::places_of(declared, value, PerFrameValueKind::Bytes, bytes.len())? {
                let start = place.offset as usize;
                if let Some(written) = pending.held.arena.get_mut(start..start + bytes.len()) {
                    written.copy_from_slice(bytes);
                }
            }
            Ok(())
        })
    }

    /// Write `typed` at each place of `value`, of `kind`.
    fn write_the_value<Value: FrameProgramArenaValue>(
        &self,
        value: &PythonFrameProgramValue,
        kind: PerFrameValueKind,
        typed: Value,
    ) -> PyResult<()> {
        self.setting(|declared, pending| {
            for place in Self::places_of(declared, value, kind, std::mem::size_of::<Value>())? {
                typed.write_into_the_arena(&mut pending.held.arena, place.offset as usize);
            }
            Ok(())
        })
    }

    /// Name `frame` for the imported slot `imported` of this frame, as `method`
    /// was asked to: `may_read_the_one_before` says, of when the message that
    /// brought it was written, whether the slot's frame before it is read while
    /// the GPU still writes it.
    fn name_for_an_import(
        &self,
        imported: &Bound<'_, PythonPassListTexture>,
        frame: &Bound<'_, PyAny>,
        method: &str,
        may_read_the_one_before: impl FnOnce(Option<BeatOfTheMessageThatBroughtAFrame>) -> bool,
    ) -> PyResult<()> {
        let stand_in = &imported.get().stand_in;
        let surface_id = bound_surface_id("frame", frame).or_else(|refusal| {
            if !refusal.is_instance_of::<PyTypeError>(frame.py()) {
                return Err(refusal);
            }
            surface_id_of_a_tensor_attribute(frame)?.ok_or_else(|| {
                PyTypeError::new_err(format!(
                    "{method} takes a GpuSurfaceHandle, a PassListTexture, a surface id \
                     string or a TensorGpuAttribute, not {}",
                    crate::python_bag_conversion::python_type_name_for_error_message(frame, "this")
                ))
            })
        })?;
        let program = self.program.get();
        let exchange_client = program.exchange_client()?;
        let ready_or_previous =
            may_read_the_one_before(exchange_client.beat_of_the_message_that_brought(&surface_id));
        let descriptor = exchange_client
            .descriptor_for_an_import_of_the_pooled_gpu_frame_named(frame.py(), &surface_id)
            .ok_or_else(|| {
                PyValueError::new_err(format!(
                    "{surface_id} is not a frame of a pool whose claim table covers it, so no \
                     imported slot can name it"
                ))
            })?;
        self.setting(|declared, pending| {
            let entry = declared
                .import_slots
                .iter()
                .position(|known| known == stand_in)
                .and_then(|slot| pending.imported.get_mut(slot))
                .ok_or_else(|| {
                    PyValueError::new_err("this program declares no such imported slot")
                })?;
            *entry = Some(FrameNamedForAnImport {
                in_the_delta: FrameProgramDeltaImportedSlot {
                    pool: descriptor.pool,
                    slot: descriptor.slot,
                    ready_or_previous: u32::from(ready_or_previous),
                    generation: descriptor.generation,
                },
                surface_id,
            });
            Ok(())
        })
    }
}

#[pymethods]
impl PythonFrameProgramFrame {
    /// Open the frame, from the values the frame before left; refused for
    /// a frame entered before, and while another frame of the program is
    /// open, so no two frames set values from the same frame before.
    fn __enter__(python_self: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        {
            let mut stands = python_self.stands.lock();
            if stands.entered {
                return Err(PyRuntimeError::new_err(
                    "this frame was already entered; open `program.frame()` for the next",
                ));
            }
            let program = python_self.program.get();
            let mut program_state = program.state.lock();
            if program_state.a_frame_is_open {
                return Err(program.refused(
                    "another frame of it is open; leave its scope before entering the next",
                ));
            }
            let FrameProgramState {
                declared,
                spare_arena,
                a_frame_is_open,
                ..
            } = &mut *program_state;
            let Some(declared) = declared.as_ref() else {
                return Err(program.refused("it is not declared"));
            };
            let mut arena = std::mem::take(spare_arena);
            arena.clear();
            arena.extend_from_slice(&declared.held.arena);
            stands.pending = Some(FramePending {
                declared_in: declared.declared_in,
                held: FrameProgramValuesHeld {
                    arena,
                    enabled: declared.held.enabled,
                    extent: declared.held.extent,
                },
                history_reset: 0,
                imported: vec![None; declared.import_slots.len()],
            });
            stands.entered = true;
            stands.entered_at = Some(std::time::Instant::now());
            *a_frame_is_open = true;
        }
        Ok(python_self)
    }

    /// Send the frame's delta and wait for the engine's answer, unless the
    /// block was left by a raise. Returns `False` always.
    #[pyo3(signature = (exception_type = None, exception = None, traceback = None))]
    fn __exit__(
        &self,
        python: Python<'_>,
        exception_type: Option<&Bound<'_, PyAny>>,
        exception: Option<&Bound<'_, PyAny>>,
        traceback: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        let _ = (exception, traceback);
        let Some(pending) = self.stands.lock().pending.take() else {
            return Ok(false);
        };
        let program = self.program.get();
        let _left = TheFrameLeft { program };
        if left_by_a_propagating_exception(exception_type) {
            program.keep_a_spare_arena(pending.held.arena);
            return Ok(false);
        }
        let ran = program.run_a_frame(python, pending)?;
        self.stands.lock().ran = Some(ran);
        Ok(false)
    }

    /// Set `value`, per-frame bytes, to `data`.
    fn set(&self, value: &Bound<'_, PythonFrameProgramValue>, data: &[u8]) -> PyResult<()> {
        self.write_the_bytes(value.get(), data)
    }

    /// Set `value`, a draw's counts, at the place of each draw naming it; a
    /// count left `None` holds what it held at that place.
    #[pyo3(signature = (
        value,
        vertex_count = None,
        instance_count = None,
        first_vertex = None,
        first_instance = None,
        index_count = None,
        first_index = None,
        vertex_offset = None,
        first_range = None,
        range_count = None,
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one count of the draw the arena carries"
    )]
    fn set_draw_counts(
        &self,
        value: &Bound<'_, PythonFrameProgramValue>,
        vertex_count: Option<u32>,
        instance_count: Option<u32>,
        first_vertex: Option<u32>,
        first_instance: Option<u32>,
        index_count: Option<u32>,
        first_index: Option<u32>,
        vertex_offset: Option<i32>,
        first_range: Option<u32>,
        range_count: Option<u32>,
    ) -> PyResult<()> {
        let value = value.get();
        self.setting(|declared, pending| {
            let places = Self::places_of(
                declared,
                value,
                PerFrameValueKind::DrawCounts,
                std::mem::size_of::<FrameProgramDrawCounts>(),
            )?;
            for place in places {
                let offset = place.offset as usize;
                let held = FrameProgramDrawCounts::read_from_the_arena(&pending.held.arena, offset)
                    .unwrap_or_default();
                FrameProgramDrawCounts {
                    vertex_count: vertex_count.unwrap_or(held.vertex_count),
                    first_vertex: first_vertex.unwrap_or(held.first_vertex),
                    index_count: index_count.unwrap_or(held.index_count),
                    first_index: first_index.unwrap_or(held.first_index),
                    vertex_offset: vertex_offset.unwrap_or(held.vertex_offset),
                    instance_count: instance_count.unwrap_or(held.instance_count),
                    first_instance: first_instance.unwrap_or(held.first_instance),
                    first_range: first_range.unwrap_or(held.first_range),
                    range_count: range_count.unwrap_or(held.range_count),
                }
                .write_into_the_arena(&mut pending.held.arena, offset);
            }
            Ok(())
        })
    }

    /// Set `value`, a dispatch's group counts, to `group_count`.
    fn set_group_count(
        &self,
        value: &Bound<'_, PythonFrameProgramValue>,
        group_count: (u32, u32, u32),
    ) -> PyResult<()> {
        self.write_the_value(
            value.get(),
            PerFrameValueKind::GroupCount,
            FrameProgramGroupCount::from(group_count),
        )
    }

    /// Set `value`, a draw's viewport and scissor: `viewport` as `(x, y,
    /// width, height, min_depth, max_depth)` and `scissor` as `(x, y, width,
    /// height)`.
    fn set_viewport_scissor(
        &self,
        value: &Bound<'_, PythonFrameProgramValue>,
        viewport: (f32, f32, f32, f32, f32, f32),
        scissor: (i32, i32, u32, u32),
    ) -> PyResult<()> {
        self.write_the_value(
            value.get(),
            PerFrameValueKind::ViewportScissor,
            FrameProgramViewportScissor {
                viewport_x: viewport.0,
                viewport_y: viewport.1,
                viewport_width: viewport.2,
                viewport_height: viewport.3,
                viewport_min_depth: viewport.4,
                viewport_max_depth: viewport.5,
                scissor_x: scissor.0,
                scissor_y: scissor.1,
                scissor_width: scissor.2,
                scissor_height: scissor.3,
            },
        )
    }

    /// Set the extent every texture and render area following the program's
    /// extent comes to; refused for a program nothing of which follows one.
    fn set_extent(&self, width: u32, height: u32) -> PyResult<()> {
        self.setting(|declared, pending| {
            if !declared.follows_an_extent {
                return Err(PyValueError::new_err(
                    "nothing of this program follows its extent; a texture or render area \
                     declared `_of_the_extent` does",
                ));
            }
            pending.held.extent = [width, height];
            Ok(())
        })
    }

    /// Run the passes the enable flag `flag` names, or skip them.
    #[pyo3(signature = (flag, enabled = true))]
    fn enable(&self, flag: &str, enabled: bool) -> PyResult<()> {
        self.setting(|declared, pending| {
            let Some(bit) = declared.enable_flags.iter().position(|known| known == flag) else {
                return Err(PyValueError::new_err(format!(
                    "no pass of this program is enabled by {flag:?}; its enable flags are {:?}",
                    declared.enable_flags
                )));
            };
            let bit = u32::try_from(bit).unwrap_or(u32::MAX);
            if enabled {
                pending.held.enabled.enable(bit);
            } else {
                pending.held.enabled.disable(bit);
            }
            Ok(())
        })
    }

    /// Have `selector` choose `candidate`: one of its candidates, or its
    /// place among them.
    fn choose(
        &self,
        selector: &Bound<'_, PythonFrameProgramSelector>,
        candidate: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let selector = selector.get();
        let chosen = match candidate.extract::<usize>() {
            Ok(place) => place,
            Err(_) => {
                let named = bound_surface_id(&selector.name, candidate)?;
                selector
                    .candidates
                    .iter()
                    .position(|known| *known == named)
                    .ok_or_else(|| {
                        PyValueError::new_err(format!(
                            "{named} is not a candidate of selector {:?}",
                            selector.name
                        ))
                    })?
            }
        };
        self.setting(|declared, pending| {
            let laid_out = declared
                .selectors
                .get(selector.index)
                .filter(|_| selector.declared_in == declared.declared_in)
                .ok_or_else(|| {
                    PyValueError::new_err(format!(
                        "selector {:?} belongs to another declaration than this frame runs",
                        selector.name
                    ))
                })?;
            let choice = u8::try_from(chosen)
                .ok()
                .filter(|_| chosen < laid_out.candidates.len())
                .ok_or_else(|| {
                    PyValueError::new_err(format!(
                        "selector {:?} chooses among {} candidates, so not candidate {chosen}",
                        selector.name,
                        laid_out.candidates.len()
                    ))
                })?;
            if let Some(byte) = pending.held.arena.get_mut(laid_out.offset as usize) {
                *byte = choice;
            }
            Ok(())
        })
    }

    /// Have the previous view of the temporal history `name` read its
    /// fallback this frame, as one never written does.
    fn reset_history(&self, name: &str) -> PyResult<()> {
        self.setting(|declared, pending| {
            let bit = declared
                .replied
                .histories
                .iter()
                .position(|known| known == name)
                .and_then(|bit| 1u64.checked_shl(u32::try_from(bit).ok()?))
                .ok_or_else(|| {
                    PyValueError::new_err(format!(
                        "this program names no temporal history {name:?}; it names {:?}",
                        declared.replied.histories
                    ))
                })?;
            pending.history_reset |= bit;
            Ok(())
        })
    }

    /// Have the imported slot `imported` read `frame` this frame: a pooled
    /// frame this helper read or acquired, as its surface handle, its surface
    /// id, or a `TensorGpuAttribute` a read returned. A frame of none of these
    /// kinds is refused with a `TypeError` naming every kind it takes. A frame
    /// a node on another rate wrote is read once the GPU has finished it, and
    /// the slot's frame before it until then.
    fn import_frame(
        &self,
        imported: &Bound<'_, PythonPassListTexture>,
        frame: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        self.name_for_an_import(imported, frame, "import_frame", |written| {
            is_of_another_rate(written, tick_of_the_run_in_progress())
        })
    }

    /// Have the imported slot `imported` read this very `frame` this frame, as
    /// `import_frame` names one, the GPU waiting for it where a node on another
    /// rate still writes it: for what is drawn from no other, as a picture
    /// with its own depth.
    fn import_frame_waiting_for_it(
        &self,
        imported: &Bound<'_, PythonPassListTexture>,
        frame: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        self.name_for_an_import(imported, frame, "import_frame_waiting_for_it", |_written| {
            false
        })
    }

    /// The surface id of the frame the imported slot `imported` read: the one
    /// this frame named with `import_frame`, or an earlier one of a node on
    /// another rate whose newer frame the GPU still wrote, or its producer had
    /// retired. `None` until the frame ran, and for a slot it named no frame for. Raises for a frame the
    /// engine read and this node named in no frame of the declaration.
    fn surface_id_read_by(
        &self,
        imported: &Bound<'_, PythonPassListTexture>,
    ) -> PyResult<Option<String>> {
        let stand_in = &imported.get().stand_in;
        self.ran(|ran| {
            let of_the_slot = ran
                .read_by_each_import
                .iter()
                .find(|of_a_slot| of_a_slot.import == *stand_in)
                .ok_or_else(|| {
                    PyValueError::new_err("this frame's program declared no such imported slot")
                })?;
            match &of_the_slot.read {
                FrameAnImportRead::NoFrame => Ok(None),
                FrameAnImportRead::Named { surface_id } => Ok(Some(surface_id.clone())),
                FrameAnImportRead::NamedByNobody(frame) => Err(PyRuntimeError::new_err(format!(
                    "tick {} of frame program {:?} read generation {} of slot {} of pool {:032x}, \
                     which no frame of its declaration named",
                    ran.tick,
                    self.program.get().name,
                    frame.generation,
                    frame.slot,
                    u128::from_be_bytes(frame.pool),
                ))),
            }
        })
        .transpose()
        .map(Option::flatten)
    }

    /// The program's count of this frame; `None` until it ran.
    #[getter]
    fn tick(&self) -> Option<u64> {
        self.ran(|ran| ran.tick)
    }

    /// The number the frame's submission is counted under among this
    /// helper's; `None` until it ran.
    #[getter]
    fn batch_number(&self) -> Option<u64> {
        self.ran(|ran| ran.batch_number)
    }

    /// The GPU times of the program's earlier frames found complete since the
    /// last answer that carried them, each named by its `tick`; empty until
    /// the frame ran.
    #[getter]
    fn gpu_times_of_completed_ticks(&self) -> Vec<PythonFrameProgramGpuTimes> {
        self.ran(|ran| ran.gpu_times_of_completed_ticks.clone())
            .unwrap_or_default()
    }

    /// The engine's CPU milliseconds on the frame through its submit,
    /// recording included; `None` until it ran.
    #[getter]
    fn cpu_ms_through_the_submit(&self) -> Option<f64> {
        self.ran(|ran| ran.split.cpu_ms_through_the_submit)
            .flatten()
    }

    /// The engine's milliseconds from just before the frame's submit until it
    /// answered; `None` until it ran.
    #[getter]
    fn gpu_wait_ms(&self) -> Option<f64> {
        self.ran(|ran| ran.split.gpu_wait_ms).flatten()
    }

    /// The engine's milliseconds resolving the frame's values and imported
    /// frames before recording it; `None` until it ran.
    #[getter]
    fn binding_resolution_ms(&self) -> Option<f64> {
        self.ran(|ran| ran.split.binding_resolution_ms).flatten()
    }

    /// How long the frame took to set, from entering its scope to its delta
    /// leaving for the engine; `None` until it ran.
    #[getter]
    fn building_ms(&self) -> Option<f64> {
        let stands = self.stands.lock();
        let entered_at = stands.entered_at?;
        Some(stands.ran.as_ref()?.split.building_ms_from(entered_at))
    }

    /// The delta's round trip less the engine's handling: writing it into
    /// shared memory and the hand-off each way; `None` until it ran.
    #[getter]
    fn wire_ms(&self) -> Option<f64> {
        self.ran(|ran| ran.split.wire_ms()).flatten()
    }

    /// The engine's milliseconds reading the frame's delta; `None` until it
    /// ran.
    #[getter]
    fn parent_decode_ms(&self) -> Option<f64> {
        self.ran(|ran| ran.split.parent_decode_ms).flatten()
    }

    /// The engine's handling of the frame less its read of the delta,
    /// resolution, CPU time through the submit and wait on the GPU; `None`
    /// until it ran.
    #[getter]
    fn parent_other_ms(&self) -> Option<f64> {
        self.ran(|ran| ran.split.parent_other_ms()).flatten()
    }

    /// When the frame's delta left for the engine, on the engine's monotonic
    /// clock; `None` until it ran.
    #[getter]
    fn sent_ns(&self) -> Option<u64> {
        self.ran(|ran| ran.split.sent_ns()).flatten()
    }

    /// When the engine's answer came back, on the clock `sent_ns` reads;
    /// `None` until it ran.
    #[getter]
    fn returned_ns(&self) -> Option<u64> {
        self.ran(|ran| ran.split.returned_ns()).flatten()
    }

    /// How long the engine blocked on the GPU's work for this node, in
    /// milliseconds: in this frame, and in everything else the node asked of it
    /// since the frame before that ran; `None` until it ran.
    #[getter]
    fn host_waits_on_gpu_work_ms(&self) -> Option<f64> {
        self.ran(|ran| ran.host_waits_on_gpu_work_ms)
    }

    /// Of `host_waits_on_gpu_work_ms`, how long the engine blocked on this
    /// frame's own submission, in milliseconds: 0 where it answered the frame
    /// at its submit; `None` until it ran.
    #[getter]
    fn host_waits_on_gpu_work_in_the_submission_ms(&self) -> Option<f64> {
        self.ran(|ran| ran.host_waits_on_gpu_work_in_the_submission_ms)
    }

    /// How many of the node's frames were on the GPU when the engine answered
    /// this one, itself among them while it still ran, and 0 where none did or
    /// the engine could not tell; `None` until it ran.
    #[getter]
    fn frames_in_flight(&self) -> Option<u32> {
        self.ran(|ran| ran.frames_in_flight)
    }

    /// A diagnostic: of `bytes_the_engine_read_from_this_helper`, the bytes of
    /// the requests this helper waited on an answer to, its log records left
    /// out. A frame sends none, so the count holds from one frame to the
    /// next while the helper asks the engine nothing else. `None` until it
    /// ran.
    #[getter]
    fn bytes_of_the_requests_the_engine_read_from_this_helper(&self) -> Option<u64> {
        self.ran(|ran| ran.bytes_of_the_requests_the_engine_read_from_this_helper)
    }

    /// A diagnostic: the bytes the engine had read from this helper's socket
    /// when it answered the frame, counted from the helper's start. A frame
    /// sends none, so the count holds from one frame to the next while
    /// nothing else is sent. `None` until it ran.
    #[getter]
    fn bytes_the_engine_read_from_this_helper(&self) -> Option<u64> {
        self.ran(|ran| ran.bytes_the_engine_read_from_this_helper)
    }
}

/// The surface id of `frame` where it is a `TensorGpuAttribute`, the GPU
/// attribute of a Tensor a read returned, whose `surface_id` names its pooled
/// frame; `None` for anything else.
fn surface_id_of_a_tensor_attribute(frame: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let tensor_gpu_attribute = frame
        .py()
        .import("tatolab.sdk.array_frame")?
        .getattr("TensorGpuAttribute")?;
    if !frame.is_instance(&tensor_gpu_attribute)? {
        return Ok(None);
    }
    frame.getattr("surface_id")?.extract().map(Some)
}

/// Whether a frame is of a node on another rate than the run reading it, so
/// the run's tick has no need of that very frame: `written` is when the message
/// that brought the frame was written, as
/// [`beat_of_the_message_that_brought`](crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient::beat_of_the_message_that_brought)
/// answers it, and `run` the tick of the run.
///
/// A frame written on the run's own tick is this tick's, and one of a node that
/// writes one every tick is of the beat's rate however far behind it is read,
/// as over a link back to a node earlier in the graph. One no message brought
/// is the node's own. A run on no tick was started by what it reads, so it
/// reads that.
pub(super) fn is_of_another_rate(
    written: Option<BeatOfTheMessageThatBroughtAFrame>,
    run: Option<TickOfARun>,
) -> bool {
    match (written, run) {
        (None, _) | (_, None) => false,
        (Some(written), Some(run)) => match run.counts {
            WhatTheTickCounts::AnIntervalOfItsOwn => true,
            WhatTheTickCounts::TheProjectsBeat
            | WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs
            | WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames
            | WhatTheTickCounts::TheProjectsBeatOnItsTimerReadUpToTheTick => {
                written.tick != Some(run.index) && !written.follows_the_tick_before
            }
        },
    }
}
