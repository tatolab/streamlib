// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The scope a frame program is declared in: every builder a pass list
//! records through, each pass recorded by the pass list itself, and what a
//! program adds to a pass: the values it takes per frame, its enable flag,
//! the selectors its bindings and targets choose through, and a render area
//! or texture whose extent follows the program's.

use std::sync::Arc;

use parking_lot::Mutex;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString};
use streamlib::sdk::iceoryx2::{
    FrameProgramArenaValue, FrameProgramDrawCounts, FrameProgramGroupCount,
    FrameProgramViewportScissor,
};

use super::super::left_by_a_propagating_exception;
use super::super::pass_list::PythonPassList;
use super::super::pass_list_textures::{
    PythonPassListTexture, of_the_extent_rule_wire_entry, what_a_stand_in_names,
};
use super::PythonFrameProgram;
use super::declaration_pass_recording::{PerFrameValueNumbering, TakenByThePass};
use super::handles::{
    DeclarationOfAProgram, PerFrameValueKind, PythonFrameProgramExtentRule,
    PythonFrameProgramPatchedBytes, PythonFrameProgramSelector, PythonFrameProgramValue,
    arena_bytes_of, extent_shifted,
};

/// Which value of one pass a program takes per frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SlotOfAPass {
    PushConstants,
    UniformBuffer(String),
    DrawCounts,
    ViewportScissor,
    GroupCount,
}

/// One value a pass takes per frame: the pass, by its place in the program,
/// which of its values, the declared value it takes it through, by its
/// place among the declaration's values, the bytes it holds until a frame
/// sets them, and the offsets it is written at into a uniform buffer's
/// declared bytes, none where it is the whole of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlotTakenByAPass {
    pub(crate) pass: usize,
    pub(crate) slot: SlotOfAPass,
    pub(crate) declared_value_index: usize,
    pub(crate) initial: Vec<u8>,
    pub(crate) patched_at_offsets: Vec<u32>,
}

/// What kind of pass one pass of a program is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PassKind {
    Draw,
    Dispatch,
    Copy,
    FillMipChain,
    BuildMeshesAgain,
}

impl PassKind {
    /// The kind as the wire names it.
    pub(super) fn wire_name(self) -> &'static str {
        match self {
            Self::Draw => "draw",
            Self::Dispatch => "dispatch",
            Self::Copy => "copy",
            Self::FillMipChain => "fill_mip_chain",
            Self::BuildMeshesAgain => "build_meshes_again",
        }
    }

    /// Its place among the per-kind counts a declaration keeps.
    pub(super) fn counted_at(self) -> usize {
        self as usize
    }
}

/// What reads a temporal history's previous view in a frame no frame
/// before wrote it.
pub(crate) enum WhenNeverWritten {
    /// Cleared to this value.
    Clear(Vec<f32>),
    /// The selector's candidate named by this surface id or stand-in.
    SelectorCandidate { selector: usize, candidate: String },
}

/// The fallback one previous view reads, by the stand-in naming it.
pub(crate) struct HistoryFallback {
    pub(crate) previous: String,
    pub(crate) reads: WhenNeverWritten,
}

/// A per-frame value a declaration declares.
pub(crate) struct DeclaredValue {
    pub(crate) name: String,
}

/// The binding or target of one pass a selector chooses for.
pub(crate) struct SelectorUse {
    pub(crate) pass: usize,
    /// What it chooses in the pass, as the wire names it.
    pub(crate) chooses: Py<PyAny>,
}

/// What a declaration recorded besides its passes.
#[derive(Default)]
pub(crate) struct DeclarationRecording {
    pub(crate) values: Vec<DeclaredValue>,
    pub(crate) selectors: Vec<Py<PythonFrameProgramSelector>>,
    /// The use of each selector, one each, by its place.
    pub(crate) selector_uses: Vec<Option<SelectorUse>>,
    pub(crate) slots_taken: Vec<SlotTakenByAPass>,
    /// The number each per-frame value the passes' wire entries name is
    /// named by, kept across the declaration's passes.
    pub(crate) per_frame_value_numbering: PerFrameValueNumbering,
    pub(crate) enable_flags: Vec<String>,
    pub(crate) pass_names: Vec<Arc<str>>,
    /// How many passes of each kind were recorded, for naming the next
    /// unnamed one.
    pub(super) passes_of_each_kind: [usize; 5],
    pub(crate) history_fallbacks: Vec<HistoryFallback>,
    pub(crate) imports: Vec<String>,
    pub(crate) follows_an_extent: bool,
    /// The extent rule each texture the engine holds was named under, by
    /// its stand-in: the bits a texture following the program's extent
    /// shifts it right by, `None` for one of a fixed extent.
    pub(crate) extent_rule_of_each_texture: Vec<(String, Option<u32>)>,
    pub(crate) entered: bool,
    pub(crate) closed: bool,
    /// The builder of a pass running on the declaration, while one runs.
    pub(super) builder_running: Option<PassKind>,
}

/// The scope one declaration of a frame program is recorded in: draws,
/// dispatches, copies, mip-chain fills and builds of a scene's meshes, as a
/// pass list records them, each with what a program adds. Leaving it normally sends the declaration
/// and keeps what its reply lays out; a refusal raises `FrameProgramRefused`
/// here. Leaving it by a raise sends nothing, and the program keeps the
/// declaration it had.
#[pyclass(name = "FrameProgramDeclaration", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonFrameProgramDeclaration {
    pub(crate) program: Py<PythonFrameProgram>,
    pub(crate) list: Py<PythonPassList>,
    pub(crate) declared_in: DeclarationOfAProgram,
    pub(crate) extent: Option<(u32, u32)>,
    pub(crate) recording: Mutex<DeclarationRecording>,
}

/// Why a builder of a declaration that was sent or discarded is refused.
const THIS_DECLARATION_IS_CLOSED: &str = "this declaration was sent or discarded; open a new \
     `program.declare()` scope to declare the program again";

/// Refuse `recording` once its declaration was sent or discarded.
pub(super) fn refused_once_closed(recording: &DeclarationRecording) -> PyResult<()> {
    if recording.closed {
        return Err(PyRuntimeError::new_err(THIS_DECLARATION_IS_CLOSED));
    }
    Ok(())
}

impl PythonFrameProgramDeclaration {
    pub(super) fn refuse_once_closed(&self) -> PyResult<()> {
        refused_once_closed(&self.recording.lock())
    }

    /// The program's extent the rule `shift` follows, refused where the
    /// declaration names no extent.
    pub(super) fn extent_following(&self, shift: u32, what: &str) -> PyResult<(u32, u32)> {
        let Some(extent) = self.extent else {
            return Err(PyValueError::new_err(format!(
                "{what} follows the program's extent, and this declaration names none; declare \
                 it as `program.declare(extent=(width, height))`"
            )));
        };
        if shift >= u32::BITS {
            return Err(PyValueError::new_err(format!(
                "{what} shifts the program's extent by {shift} bits; a shift is below 32"
            )));
        }
        self.recording.lock().follows_an_extent = true;
        Ok(extent_shifted(extent, shift))
    }

    /// Hand `value` back as declared in this declaration, refused for one of
    /// another program or declaration, or of another kind than `kind`.
    pub(super) fn value_of_this_declaration<'py>(
        &self,
        value: &'py Bound<'py, PythonFrameProgramValue>,
        kind: PerFrameValueKind,
        used_as: &str,
    ) -> PyResult<&'py PythonFrameProgramValue> {
        let value = value.get();
        if value.declared_in != self.declared_in {
            return Err(PyValueError::new_err(format!(
                "per-frame value {:?} was declared in another declaration; a declaration names \
                 only the values it declares",
                value.name
            )));
        }
        if value.kind != kind {
            return Err(PyValueError::new_err(format!(
                "per-frame value {:?} holds {}, and {used_as} takes {}",
                value.name,
                value.kind.named(),
                kind.named()
            )));
        }
        Ok(value)
    }

    /// Note that the texture the engine holds as `stand_in` was named under
    /// the extent rule `shift`, the bits it shifts the program's extent
    /// right by, or `None` for a fixed extent: refused for one named before
    /// under another.
    pub(super) fn note_the_extent_rule(&self, stand_in: &str, shift: Option<u32>) -> PyResult<()> {
        let mut recording = self.recording.lock();
        match recording
            .extent_rule_of_each_texture
            .iter()
            .find(|(known, _)| known == stand_in)
        {
            Some((_, known_shift)) if *known_shift == shift => Ok(()),
            Some(_) => Err(PyValueError::new_err(format!(
                "{} is already named in this declaration under another extent rule; a \
                 declaration names each texture of a fixed extent, or following the program's \
                 by one shift",
                what_a_stand_in_names(stand_in).unwrap_or(stand_in)
            ))),
            None => {
                recording
                    .extent_rule_of_each_texture
                    .push((stand_in.to_string(), shift));
                Ok(())
            }
        }
    }

    /// Rewrite the extent rule of the texture the engine holds as `named`
    /// to follow the program's extent shifted by `shift`.
    pub(super) fn follow_the_extent(
        &self,
        python: Python<'_>,
        named: &PythonPassListTexture,
        shift: u32,
    ) -> PyResult<()> {
        let resource = self
            .list
            .get()
            .resource_held_as(python, &named.stand_in)
            .ok_or_else(|| PyRuntimeError::new_err("the pass list holds no such texture"))?;
        let rule = of_the_extent_rule_wire_entry(python, shift)?;
        for (_, texture) in resource.iter() {
            texture
                .get_item("shape")?
                .set_item("extent_rule", rule.clone())?;
        }
        Ok(())
    }

    /// Declare a value of `kind` named `name`, holding `initial`.
    fn declare_a_value(
        &self,
        name: &str,
        kind: PerFrameValueKind,
        initial: Vec<u8>,
    ) -> PyResult<PythonFrameProgramValue> {
        self.refuse_once_closed()?;
        let mut recording = self.recording.lock();
        if recording.values.iter().any(|known| known.name == name) {
            return Err(PyValueError::new_err(format!(
                "this declaration already names a per-frame value {name:?}; each is named once"
            )));
        }
        recording.values.push(DeclaredValue {
            name: name.to_string(),
        });
        Ok(PythonFrameProgramValue {
            name: name.to_string(),
            kind,
            declared_in: self.declared_in,
            index: recording.values.len() - 1,
            initial,
        })
    }
}

/// The draw counts the wire entry `draw` names.
fn draw_counts_named_by(draw: &Bound<'_, PyAny>) -> PyResult<FrameProgramDrawCounts> {
    let count = |field: &str| -> PyResult<u32> { draw.get_item(field)?.extract() };
    Ok(FrameProgramDrawCounts {
        vertex_count: count("vertex_count")?,
        first_vertex: count("first_vertex")?,
        index_count: count("index_count")?,
        first_index: count("first_index")?,
        vertex_offset: draw.get_item("vertex_offset")?.extract()?,
        instance_count: count("instance_count")?,
        first_instance: count("first_instance")?,
        first_range: count("first_range")?,
        range_count: count("range_count")?,
    })
}

/// Name `viewport_scissor` on the draw's wire entry `entry`, as its
/// viewport and scissor.
fn name_the_viewport_and_scissor(
    entry: &Bound<'_, PyDict>,
    viewport_scissor: &FrameProgramViewportScissor,
) -> PyResult<()> {
    let python = entry.py();
    let viewport = PyDict::new(python);
    viewport.set_item("x", viewport_scissor.viewport_x)?;
    viewport.set_item("y", viewport_scissor.viewport_y)?;
    viewport.set_item("width", viewport_scissor.viewport_width)?;
    viewport.set_item("height", viewport_scissor.viewport_height)?;
    viewport.set_item("min_depth", viewport_scissor.viewport_min_depth)?;
    viewport.set_item("max_depth", viewport_scissor.viewport_max_depth)?;
    let scissor = PyDict::new(python);
    scissor.set_item("x", viewport_scissor.scissor_x)?;
    scissor.set_item("y", viewport_scissor.scissor_y)?;
    scissor.set_item("width", viewport_scissor.scissor_width)?;
    scissor.set_item("height", viewport_scissor.scissor_height)?;
    entry.set_item("viewport", viewport)?;
    entry.set_item("scissor", scissor)
}

#[pymethods]
impl PythonFrameProgramDeclaration {
    fn __enter__(python_self: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        {
            let mut recording = python_self.recording.lock();
            refused_once_closed(&recording)?;
            if recording.entered {
                return Err(PyRuntimeError::new_err(
                    "this declaration was already entered; a declaration's scope is entered \
                     once",
                ));
            }
            recording.entered = true;
        }
        Ok(python_self)
    }

    /// Send the declaration, unless the block was left by a raise, which
    /// propagates as it was; refused, naming it, while a builder of the
    /// declaration runs. An exit refused while another thread's builder runs
    /// leaves the declaration open and unsent, so a declaration is recorded
    /// on one thread. Returns `False` always.
    #[pyo3(signature = (exception_type = None, exception = None, traceback = None))]
    fn __exit__(
        &self,
        python: Python<'_>,
        exception_type: Option<&Bound<'_, PyAny>>,
        exception: Option<&Bound<'_, PyAny>>,
        traceback: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        let _ = (exception, traceback);
        let recording = {
            let mut recording = self.recording.lock();
            if recording.closed {
                return Ok(false);
            }
            if let Some(running) = recording.builder_running {
                return Err(PyRuntimeError::new_err(format!(
                    "this declaration's scope was left while `{}` runs; leave it once its \
                     passes are recorded",
                    running.wire_name()
                )));
            }
            std::mem::replace(
                &mut *recording,
                DeclarationRecording {
                    entered: true,
                    closed: true,
                    ..DeclarationRecording::default()
                },
            )
        };
        if left_by_a_propagating_exception(exception_type) {
            drop(self.list.get().take_for_a_frame_program());
            return Ok(false);
        }
        let recorded = self.list.get().take_for_a_frame_program();
        self.program
            .get()
            .send_a_declaration(python, self, recording, recorded)?;
        Ok(false)
    }

    /// The rule of a render area that follows the program's extent, each
    /// side shifted right by `shift`, passed to `draw` as its `extent`.
    #[pyo3(signature = (shift = 0))]
    fn of_the_extent(&self, shift: u32) -> PyResult<PythonFrameProgramExtentRule> {
        self.extent_following(shift, "a render area")?;
        Ok(PythonFrameProgramExtentRule { shift })
    }

    /// Bytes the program takes per frame, holding `initial` until a frame
    /// sets them: passed as a draw's or a dispatch's `push_constants`, or as
    /// a draw's uniform-buffer binding.
    fn per_frame_bytes(&self, name: &str, initial: Vec<u8>) -> PyResult<PythonFrameProgramValue> {
        self.declare_a_value(name, PerFrameValueKind::Bytes, initial)
    }

    /// `data`, declared once as a draw's uniform buffer, with `value`, per-frame
    /// bytes of this declaration, written into it at each of the byte offsets
    /// `at` every frame: passed as a draw's uniform-buffer binding. Refused for
    /// a value of no bytes, for no offset, for an offset the value would end
    /// past `data` at, and for two offsets it would overlap itself at.
    fn patched(
        &self,
        data: Vec<u8>,
        value: &Bound<'_, PythonFrameProgramValue>,
        at: Vec<u32>,
    ) -> PyResult<PythonFrameProgramPatchedBytes> {
        let taken =
            self.value_of_this_declaration(value, PerFrameValueKind::Bytes, "patched bytes")?;
        if taken.initial.is_empty() {
            return Err(PyValueError::new_err(format!(
                "per-frame value {:?} is 0 bytes; patched bytes take at least one",
                taken.name
            )));
        }
        if at.is_empty() {
            return Err(PyValueError::new_err(format!(
                "per-frame value {:?} is written into the bytes at no offset; name at least one",
                taken.name
            )));
        }
        let mut bytes = data;
        let declared = bytes.len();
        for offset in &at {
            let start = *offset as usize;
            let Some(place) = bytes.get_mut(start..start + taken.initial.len()) else {
                return Err(PyValueError::new_err(format!(
                    "per-frame value {:?} of {} bytes at byte {start} ends at byte {}, past the \
                     {declared} bytes it is written into",
                    taken.name,
                    taken.initial.len(),
                    start + taken.initial.len()
                )));
            };
            place.copy_from_slice(&taken.initial);
        }
        let mut sorted = at.clone();
        sorted.sort_unstable();
        if let Some(pair) = sorted
            .windows(2)
            .find(|pair| pair[0] as usize + taken.initial.len() > pair[1] as usize)
        {
            return Err(PyValueError::new_err(format!(
                "per-frame value {:?} of {} bytes at bytes {} and {} overlaps itself",
                taken.name,
                taken.initial.len(),
                pair[0],
                pair[1]
            )));
        }
        Ok(PythonFrameProgramPatchedBytes {
            declared_in: self.declared_in,
            bytes,
            value: value.clone().unbind(),
            patched_at_offsets: at,
        })
    }

    /// A draw's counts, taken per frame: passed as a draw's `draw_counts`,
    /// holding the counts the draw names until a frame sets them.
    fn per_frame_draw_counts(&self, name: &str) -> PyResult<PythonFrameProgramValue> {
        self.declare_a_value(name, PerFrameValueKind::DrawCounts, Vec::new())
    }

    /// A draw's viewport and scissor, taken per frame: passed as the
    /// `viewport_scissor` of a draw over a fixed extent, holding the whole
    /// extent until a frame sets them.
    fn per_frame_viewport_scissor(&self, name: &str) -> PyResult<PythonFrameProgramValue> {
        self.declare_a_value(name, PerFrameValueKind::ViewportScissor, Vec::new())
    }

    /// A dispatch's group counts, taken per frame: passed as a dispatch's
    /// `group_count`, holding `initial` until a frame sets them.
    #[pyo3(signature = (name, initial = (1, 1, 1)))]
    fn per_frame_group_count(
        &self,
        name: &str,
        initial: (u32, u32, u32),
    ) -> PyResult<PythonFrameProgramValue> {
        self.declare_a_value(
            name,
            PerFrameValueKind::GroupCount,
            arena_bytes_of(FrameProgramGroupCount::from(initial)),
        )
    }

    /// A copy, as `PassList.copy` records it, run only in a frame that
    /// enables `enabled_by` where it names an enable flag.
    #[pyo3(signature = (source, destination, name = None, enabled_by = None))]
    fn copy(
        &self,
        python: Python<'_>,
        source: &Bound<'_, PyAny>,
        destination: &Bound<'_, PyAny>,
        name: Option<&str>,
        enabled_by: Option<&str>,
    ) -> PyResult<()> {
        let _running = self.a_builder_runs(PassKind::Copy)?;
        let arguments = PyDict::new(python);
        arguments.set_item("source", source)?;
        arguments.set_item("destination", destination)?;
        arguments.set_item("name", name)?;
        self.record_a_pass(
            python,
            PassKind::Copy,
            &arguments,
            name,
            enabled_by,
            TakenByThePass::of_the_pass(self.list.get().passes_recorded()),
            |_, _| Ok(()),
        )
    }

    /// A mip-chain fill, as `PassList.fill_mip_chain` records it, run only
    /// in a frame that enables `enabled_by` where it names an enable flag.
    #[pyo3(signature = (texture, name = None, enabled_by = None))]
    fn fill_mip_chain(
        &self,
        python: Python<'_>,
        texture: &Bound<'_, PyAny>,
        name: Option<&str>,
        enabled_by: Option<&str>,
    ) -> PyResult<()> {
        let _running = self.a_builder_runs(PassKind::FillMipChain)?;
        let arguments = PyDict::new(python);
        arguments.set_item("texture", texture)?;
        arguments.set_item("name", name)?;
        self.record_a_pass(
            python,
            PassKind::FillMipChain,
            &arguments,
            name,
            enabled_by,
            TakenByThePass::of_the_pass(self.list.get().passes_recorded()),
            |_, _| Ok(()),
        )
    }

    /// A build of meshes of a scene again, as `PassList.build_meshes_again`
    /// records it, run only in a frame that enables `enabled_by` where it
    /// names an enable flag.
    #[pyo3(signature = (structure, corners, meshes, stride = 12, position_offset = 0, name = None, enabled_by = None))]
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one argument a pass list's build takes, or one a program adds"
    )]
    fn build_meshes_again(
        &self,
        python: Python<'_>,
        structure: &Bound<'_, PyAny>,
        corners: &Bound<'_, PyAny>,
        meshes: &Bound<'_, PyAny>,
        stride: u32,
        position_offset: u32,
        name: Option<&str>,
        enabled_by: Option<&str>,
    ) -> PyResult<()> {
        let _running = self.a_builder_runs(PassKind::BuildMeshesAgain)?;
        let arguments = PyDict::new(python);
        arguments.set_item("structure", structure)?;
        arguments.set_item("corners", corners)?;
        arguments.set_item("meshes", meshes)?;
        arguments.set_item("stride", stride)?;
        arguments.set_item("position_offset", position_offset)?;
        arguments.set_item("name", name)?;
        self.record_a_pass(
            python,
            PassKind::BuildMeshesAgain,
            &arguments,
            name,
            enabled_by,
            TakenByThePass::of_the_pass(self.list.get().passes_recorded()),
            |_, _| Ok(()),
        )
    }

    /// A dispatch, as `PassList.dispatch` records it: `push_constants` may
    /// be a per-frame value of bytes and `group_count` a per-frame value of
    /// group counts, and a binding a selector; run only in a frame that
    /// enables `enabled_by` where it names an enable flag.
    #[pyo3(signature = (kernel, bindings, group_count, push_constants = None, name = None, enabled_by = None))]
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one argument a pass list's dispatch takes, or one a program adds"
    )]
    fn dispatch(
        &self,
        python: Python<'_>,
        kernel: &Bound<'_, PyAny>,
        bindings: &Bound<'_, PyDict>,
        group_count: &Bound<'_, PyAny>,
        push_constants: Option<&Bound<'_, PyAny>>,
        name: Option<&str>,
        enabled_by: Option<&str>,
    ) -> PyResult<()> {
        let _running = self.a_builder_runs(PassKind::Dispatch)?;
        let mut taken = TakenByThePass::of_the_pass(self.list.get().passes_recorded());
        let bindings = self.bindings_of_the_pass(python, bindings, false, &mut taken)?;
        let push_constants = self.push_constants_of_the_pass(python, push_constants, &mut taken)?;
        let group_count = match group_count.cast::<PythonFrameProgramValue>() {
            Ok(value) => {
                let value = self.value_of_this_declaration(
                    value,
                    PerFrameValueKind::GroupCount,
                    "group_count",
                )?;
                taken.slots.push(SlotTakenByAPass {
                    pass: taken.pass,
                    slot: SlotOfAPass::GroupCount,
                    declared_value_index: value.index,
                    initial: value.initial.clone(),
                    patched_at_offsets: Vec::new(),
                });
                FrameProgramGroupCount::read_from_the_arena(&value.initial, 0).unwrap_or_default()
            }
            Err(_) => FrameProgramGroupCount::from(group_count.extract::<(u32, u32, u32)>()?),
        };
        let arguments = PyDict::new(python);
        arguments.set_item("kernel", kernel)?;
        arguments.set_item("bindings", bindings)?;
        arguments.set_item("group_count", (group_count.x, group_count.y, group_count.z))?;
        arguments.set_item("push_constants", push_constants)?;
        arguments.set_item("name", name)?;
        self.record_a_pass(
            python,
            PassKind::Dispatch,
            &arguments,
            name,
            enabled_by,
            taken,
            |_, _| Ok(()),
        )
    }

    /// A draw, as `PassList.draw` records it: `extent` may be the rule
    /// `of_the_extent` answers, `push_constants` and a uniform-buffer
    /// binding a per-frame value of bytes, a binding, color target or depth
    /// target a selector, `draw_counts` a per-frame value of a draw's counts
    /// and `viewport_scissor` one of a viewport and scissor; run only in a
    /// frame that enables `enabled_by` where it names an enable flag. `draws`
    /// names what the pass draws, such as its materials, for a recording.
    #[pyo3(signature = (
        kernel,
        bindings,
        color_targets,
        extent,
        vertex_count = None,
        instance_count = 1,
        first_vertex = 0,
        first_instance = 0,
        push_constants = None,
        vertex_buffers = None,
        index_buffer = None,
        index_type = "uint32",
        index_count = None,
        first_index = 0,
        vertex_offset = 0,
        depth_target = None,
        keep = None,
        color_target_mip_levels = None,
        color_target_array_layers = None,
        name = None,
        enabled_by = None,
        draw_counts = None,
        viewport_scissor = None,
        index_ranges = None,
        range_count = None,
        first_range = 0,
        shading_rates = None,
        draws = None,
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one argument a pass list's draw takes, or one a program adds"
    )]
    fn draw(
        &self,
        python: Python<'_>,
        kernel: &Bound<'_, PyAny>,
        bindings: &Bound<'_, PyDict>,
        color_targets: &Bound<'_, PyAny>,
        extent: &Bound<'_, PyAny>,
        vertex_count: Option<u32>,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
        push_constants: Option<&Bound<'_, PyAny>>,
        vertex_buffers: Option<&Bound<'_, PyAny>>,
        index_buffer: Option<&Bound<'_, PyAny>>,
        index_type: &str,
        index_count: Option<u32>,
        first_index: u32,
        vertex_offset: i32,
        depth_target: Option<&Bound<'_, PyAny>>,
        keep: Option<&Bound<'_, PyAny>>,
        color_target_mip_levels: Option<Vec<u32>>,
        color_target_array_layers: Option<Vec<u32>>,
        name: Option<&str>,
        enabled_by: Option<&str>,
        draw_counts: Option<&Bound<'_, PythonFrameProgramValue>>,
        viewport_scissor: Option<&Bound<'_, PythonFrameProgramValue>>,
        index_ranges: Option<&Bound<'_, PyAny>>,
        range_count: Option<u32>,
        first_range: u32,
        shading_rates: Option<&Bound<'_, PyAny>>,
        draws: Option<Vec<String>>,
    ) -> PyResult<()> {
        let _running = self.a_builder_runs(PassKind::Draw)?;
        let mut taken = TakenByThePass::of_the_pass(self.list.get().passes_recorded());
        let pass = taken.pass;
        let (extent, follows_the_extent) = match extent.cast::<PythonFrameProgramExtentRule>() {
            Ok(rule) => {
                let shift = rule.get().shift;
                (self.extent_following(shift, "a render area")?, Some(shift))
            }
            Err(_) => (extent.extract::<(u32, u32)>()?, None),
        };
        let bindings = self.bindings_of_the_pass(python, bindings, true, &mut taken)?;
        let push_constants = self.push_constants_of_the_pass(python, push_constants, &mut taken)?;
        let targets = PyList::empty(python);
        for (place, target) in color_targets.try_iter()?.enumerate() {
            targets.append(self.in_place_of_a_selector(
                python,
                &target?,
                || {
                    let chooses = PyDict::new(python);
                    chooses.set_item("color_target", place)?;
                    Ok(chooses.into_any())
                },
                &mut taken,
            )?)?;
        }
        let depth_target = depth_target
            .map(|target| {
                self.in_place_of_a_selector(
                    python,
                    target,
                    || Ok(PyString::new(python, "depth_target").into_any()),
                    &mut taken,
                )
            })
            .transpose()?;
        let keep = keep
            .map(|kept| -> PyResult<Bound<'_, PyList>> {
                let in_place = PyList::empty(python);
                for target in kept.try_iter()? {
                    let target = target?;
                    match target.cast::<PythonFrameProgramSelector>() {
                        Ok(selector) => {
                            in_place.append(selector.get().first_candidate.bind(python))?
                        }
                        Err(_) => in_place.append(target)?,
                    }
                }
                Ok(in_place)
            })
            .transpose()?;
        let draw_counts = draw_counts
            .map(|value| {
                self.value_of_this_declaration(value, PerFrameValueKind::DrawCounts, "draw_counts")
            })
            .transpose()?;
        let viewport_scissor = viewport_scissor
            .map(|value| {
                self.value_of_this_declaration(
                    value,
                    PerFrameValueKind::ViewportScissor,
                    "viewport_scissor",
                )
            })
            .transpose()?;
        let arguments = PyDict::new(python);
        arguments.set_item("kernel", kernel)?;
        arguments.set_item("bindings", bindings)?;
        arguments.set_item("color_targets", targets)?;
        arguments.set_item("extent", extent)?;
        arguments.set_item("vertex_count", vertex_count)?;
        arguments.set_item("instance_count", instance_count)?;
        arguments.set_item("first_vertex", first_vertex)?;
        arguments.set_item("first_instance", first_instance)?;
        arguments.set_item("push_constants", push_constants)?;
        if let Some(vertex_buffers) = vertex_buffers {
            arguments.set_item("vertex_buffers", vertex_buffers)?;
        }
        arguments.set_item("index_buffer", index_buffer)?;
        arguments.set_item("index_type", index_type)?;
        arguments.set_item("index_count", index_count)?;
        arguments.set_item("first_index", first_index)?;
        arguments.set_item("vertex_offset", vertex_offset)?;
        arguments.set_item("index_ranges", index_ranges)?;
        arguments.set_item("range_count", range_count)?;
        arguments.set_item("first_range", first_range)?;
        arguments.set_item("depth_target", depth_target)?;
        arguments.set_item("keep", keep)?;
        arguments.set_item("color_target_mip_levels", color_target_mip_levels)?;
        arguments.set_item("color_target_array_layers", color_target_array_layers)?;
        arguments.set_item("shading_rates", shading_rates)?;
        arguments.set_item("name", name)?;
        self.record_a_pass(
            python,
            PassKind::Draw,
            &arguments,
            name,
            enabled_by,
            taken,
            |entry, slots| {
                if let Some(draws) = draws.filter(|draws| !draws.is_empty()) {
                    entry.set_item("draws", draws)?;
                }
                if let Some(shift) = follows_the_extent {
                    entry.set_item("render_area", of_the_extent_rule_wire_entry(python, shift)?)?;
                }
                if let Some(value) = draw_counts {
                    let draw = entry.get_item("draw")?.ok_or_else(|| {
                        PyRuntimeError::new_err("the draw's wire entry names no draw")
                    })?;
                    slots.push(SlotTakenByAPass {
                        pass,
                        slot: SlotOfAPass::DrawCounts,
                        declared_value_index: value.index,
                        initial: arena_bytes_of(draw_counts_named_by(&draw)?),
                        patched_at_offsets: Vec::new(),
                    });
                }
                if let Some(value) = viewport_scissor {
                    let (width, height) = extent;
                    let whole_extent = FrameProgramViewportScissor {
                        viewport_x: 0.0,
                        viewport_y: 0.0,
                        viewport_width: width as f32,
                        viewport_height: height as f32,
                        viewport_min_depth: 0.0,
                        viewport_max_depth: 1.0,
                        scissor_x: 0,
                        scissor_y: 0,
                        scissor_width: width,
                        scissor_height: height,
                    };
                    name_the_viewport_and_scissor(entry, &whole_extent)?;
                    slots.push(SlotTakenByAPass {
                        pass,
                        slot: SlotOfAPass::ViewportScissor,
                        declared_value_index: value.index,
                        initial: arena_bytes_of(whole_extent),
                        patched_at_offsets: Vec::new(),
                    });
                }
                Ok(())
            },
        )
    }
}
