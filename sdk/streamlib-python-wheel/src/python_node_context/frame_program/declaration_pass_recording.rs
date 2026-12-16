// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One pass of a declaration recorded: its bindings and push constants with
//! each per-frame value and selector put in place, recorded by the pass
//! list, then finished with its enable bit and the values it takes per
//! frame, and only then noted in the declaration, so a pass refused at any
//! step leaves the declaration as it was.

use std::sync::Arc;

use pyo3::exceptions::{PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyString, PyTuple};
use streamlib::sdk::iceoryx2::FRAME_PROGRAM_DELTA_ENABLE_BITS;

use super::declaration::{
    PassKind, PythonFrameProgramDeclaration, SelectorUse, SlotOfAPass, SlotTakenByAPass,
    refused_once_closed,
};
use super::handles::{
    PerFrameValueKind, PythonFrameProgramPatchedBytes, PythonFrameProgramSelector,
    PythonFrameProgramValue,
};

/// A selector one pass names, by its place among the declaration's, and
/// what it chooses in the pass, as the wire names it.
pub(super) struct SelectorNamedByThePass {
    selector: usize,
    chooses: Py<PyAny>,
}

/// What one pass, by its place in the program, takes from the declaration
/// as it is recorded: the values it takes per frame and the selectors it
/// names, noted in the declaration once the list recorded the pass.
pub(super) struct TakenByThePass {
    pub(super) pass: usize,
    pub(super) slots: Vec<SlotTakenByAPass>,
    selectors: Vec<SelectorNamedByThePass>,
}

impl TakenByThePass {
    /// What the pass at `pass` takes, before any of it is named.
    pub(super) fn of_the_pass(pass: usize) -> Self {
        Self {
            pass,
            slots: Vec::new(),
            selectors: Vec::new(),
        }
    }
}

/// The builder of a pass running on a declaration, noted as running until
/// this drops, on every path the builder leaves by.
#[must_use = "the builder counts as running only while this is held"]
pub(super) struct PassBuilderRunningOnTheDeclaration<'declaration> {
    declaration: &'declaration PythonFrameProgramDeclaration,
}

impl Drop for PassBuilderRunningOnTheDeclaration<'_> {
    fn drop(&mut self) {
        self.declaration.recording.lock().builder_running = None;
    }
}

impl PythonFrameProgramDeclaration {
    /// Note the builder of a pass of `kind` as the builder running on the declaration until what
    /// this answers drops: refused for a declaration sent or discarded, and,
    /// naming both, while another builder of it runs, as one does when what
    /// a builder reads of its arguments, a generator of targets or a
    /// sequence of buffers, calls another, or when another thread does.
    pub(super) fn a_builder_runs(
        &self,
        kind: PassKind,
    ) -> PyResult<PassBuilderRunningOnTheDeclaration<'_>> {
        let mut recording = self.recording.lock();
        refused_once_closed(&recording)?;
        if let Some(running) = recording.builder_running {
            return Err(PyRuntimeError::new_err(format!(
                "`{}` was called on this declaration while `{}` runs; record each pass on its \
                 own",
                kind.wire_name(),
                running.wire_name()
            )));
        }
        recording.builder_running = Some(kind);
        Ok(PassBuilderRunningOnTheDeclaration { declaration: self })
    }

    /// `bound`, a binding's value or a target, with a selector put in place
    /// by its first candidate and noted in `taken` as choosing `chooses` of
    /// the pass: refused for a selector of another declaration, and for one
    /// already named, by this pass or by another.
    pub(super) fn in_place_of_a_selector<'py>(
        &self,
        python: Python<'py>,
        bound: &Bound<'py, PyAny>,
        chooses: impl FnOnce() -> PyResult<Bound<'py, PyAny>>,
        taken: &mut TakenByThePass,
    ) -> PyResult<Bound<'py, PyAny>> {
        let Ok(selector) = bound.cast::<PythonFrameProgramSelector>() else {
            return Ok(bound.clone());
        };
        let selector = selector.get();
        if selector.declared_in != self.declared_in {
            return Err(PyValueError::new_err(format!(
                "selector {:?} was declared in another declaration",
                selector.name
            )));
        }
        let chooses = chooses()?.unbind();
        let named_by_another_pass = self
            .recording
            .lock()
            .selector_uses
            .get(selector.index)
            .is_some_and(Option::is_some);
        let named_by_this_pass = taken
            .selectors
            .iter()
            .any(|named| named.selector == selector.index);
        if named_by_another_pass || named_by_this_pass {
            return Err(PyValueError::new_err(format!(
                "selector {:?} is already named by a binding or target; a selector chooses for \
                 one",
                selector.name
            )));
        }
        taken.selectors.push(SelectorNamedByThePass {
            selector: selector.index,
            chooses,
        });
        Ok(selector.first_candidate.bind(python).clone())
    }

    /// `bindings`, each per-frame value put in place by its bytes and noted
    /// in `taken` as the uniform buffer the pass takes per frame, where
    /// `uniform_buffers` allows one, and each selector by its first
    /// candidate.
    pub(super) fn bindings_of_the_pass<'py>(
        &self,
        python: Python<'py>,
        bindings: &Bound<'py, PyDict>,
        uniform_buffers: bool,
        taken: &mut TakenByThePass,
    ) -> PyResult<Bound<'py, PyDict>> {
        let recorded = PyDict::new(python);
        for (name, bound) in bindings.iter() {
            let binding_name: String = name.extract()?;
            if let Ok(value) = bound.cast::<PythonFrameProgramValue>() {
                if !uniform_buffers {
                    return Err(PyValueError::new_err(format!(
                        "binding {binding_name:?} names per-frame value {:?}; a dispatch takes \
                         per frame its push constants and group counts, and no binding",
                        value.get().name
                    )));
                }
                let value =
                    self.value_of_this_declaration(value, PerFrameValueKind::Bytes, "a binding")?;
                recorded.set_item(&name, PyBytes::new(python, &value.initial))?;
                taken.slots.push(SlotTakenByAPass {
                    pass: taken.pass,
                    slot: SlotOfAPass::UniformBuffer(binding_name),
                    declared_value_index: value.index,
                    initial: value.initial.clone(),
                    patched_at_offsets: Vec::new(),
                });
                continue;
            }
            if let Ok(patched) = bound.cast::<PythonFrameProgramPatchedBytes>() {
                let patched = patched.get();
                if !uniform_buffers || patched.declared_in != self.declared_in {
                    return Err(PyValueError::new_err(format!(
                        "binding {binding_name:?} names patched bytes a draw of this declaration \
                         takes as its uniform buffer; a dispatch takes none, and another \
                         declaration's are not this one's"
                    )));
                }
                let value = patched.value.get();
                recorded.set_item(&name, PyBytes::new(python, &patched.bytes))?;
                taken.slots.push(SlotTakenByAPass {
                    pass: taken.pass,
                    slot: SlotOfAPass::UniformBuffer(binding_name),
                    declared_value_index: value.index,
                    initial: value.initial.clone(),
                    patched_at_offsets: patched.patched_at_offsets.clone(),
                });
                continue;
            }
            let is_a_sequence = !bound.is_instance_of::<PyString>()
                && !bound.is_instance_of::<PyBytes>()
                && (bound.is_instance_of::<PyList>() || bound.is_instance_of::<PyTuple>());
            if is_a_sequence {
                let elements = PyList::empty(python);
                for (element, entry) in bound.try_iter()?.enumerate() {
                    elements.append(self.in_place_of_a_selector(
                        python,
                        &entry?,
                        || a_binding_chosen(python, &binding_name, element),
                        taken,
                    )?)?;
                }
                recorded.set_item(name, elements)?;
                continue;
            }
            recorded.set_item(
                name,
                self.in_place_of_a_selector(
                    python,
                    &bound,
                    || a_binding_chosen(python, &binding_name, 0),
                    taken,
                )?,
            )?;
        }
        Ok(recorded)
    }

    /// The bytes `push_constants` passes the pass, noting in `taken` the
    /// slot a per-frame value of them takes.
    pub(super) fn push_constants_of_the_pass<'py>(
        &self,
        python: Python<'py>,
        push_constants: Option<&Bound<'py, PyAny>>,
        taken: &mut TakenByThePass,
    ) -> PyResult<Option<Bound<'py, PyBytes>>> {
        let Some(push_constants) = push_constants else {
            return Ok(None);
        };
        if let Ok(value) = push_constants.cast::<PythonFrameProgramValue>() {
            let value =
                self.value_of_this_declaration(value, PerFrameValueKind::Bytes, "push_constants")?;
            taken.slots.push(SlotTakenByAPass {
                pass: taken.pass,
                slot: SlotOfAPass::PushConstants,
                declared_value_index: value.index,
                initial: value.initial.clone(),
                patched_at_offsets: Vec::new(),
            });
            return Ok(Some(PyBytes::new(python, &value.initial)));
        }
        push_constants
            .cast::<PyBytes>()
            .map(|bytes| Some(bytes.clone()))
            .map_err(|_| {
                PyTypeError::new_err("push_constants is bytes or a per-frame value of bytes")
            })
    }

    /// Record a pass of `kind` through the list's builder named as `kind` is,
    /// called with `arguments`, and finish it: name it, give it its enable
    /// bit, and note on its wire entry the values it takes per frame, once
    /// `finish` has written what it adds to the entry; then note in the
    /// declaration everything `taken` holds. An enable flag past the most a
    /// program names is refused before the list records the pass, and a
    /// pass refused once recorded is dropped from the list, so a refused
    /// pass leaves the declaration as it was.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one part of the pass the list records and the program finishes"
    )]
    pub(super) fn record_a_pass<'py>(
        &self,
        python: Python<'py>,
        kind: PassKind,
        arguments: &Bound<'py, PyDict>,
        name: Option<&str>,
        enabled_by: Option<&str>,
        mut taken: TakenByThePass,
        finish: impl FnOnce(&Bound<'py, PyDict>, &mut Vec<SlotTakenByAPass>) -> PyResult<()>,
    ) -> PyResult<()> {
        let enable_bit = enabled_by
            .map(|flag| self.enable_bit_of(flag))
            .transpose()?;
        self.list
            .bind(python)
            .call_method(kind.wire_name(), (), Some(arguments))?;
        let numbered_before = self.recording.lock().per_frame_value_numbering.len();
        if let Err(refusal) =
            self.finish_the_last_pass(python, kind, enable_bit, &mut taken.slots, finish)
        {
            self.list.get().forget_the_last_pass();
            self.recording
                .lock()
                .per_frame_value_numbering
                .truncate(numbered_before);
            return Err(refusal);
        }
        let mut recording = self.recording.lock();
        if let Some(flag) = enabled_by
            && !recording.enable_flags.iter().any(|known| known == flag)
        {
            recording.enable_flags.push(flag.to_string());
        }
        let earlier_of_its_kind = recording.passes_of_each_kind[kind.counted_at()];
        recording.passes_of_each_kind[kind.counted_at()] += 1;
        recording.pass_names.push(match name {
            Some(name) => Arc::from(name),
            None => Arc::from(format!(
                "{} {earlier_of_its_kind} of this program",
                kind.wire_name()
            )),
        });
        recording.slots_taken.extend(taken.slots);
        for named in taken.selectors {
            if let Some(unused) = recording.selector_uses.get_mut(named.selector) {
                *unused = Some(SelectorUse {
                    pass: taken.pass,
                    chooses: named.chooses,
                });
            }
        }
        Ok(())
    }

    /// The enable bit of the flag `flag`: the one it has, or the next for a
    /// flag no pass names, refused as `FrameProgramRefused` past the most a
    /// program names.
    fn enable_bit_of(&self, flag: &str) -> PyResult<usize> {
        let recording = self.recording.lock();
        match recording
            .enable_flags
            .iter()
            .position(|known| known == flag)
        {
            Some(bit) => Ok(bit),
            None if recording.enable_flags.len() >= FRAME_PROGRAM_DELTA_ENABLE_BITS => {
                Err(self.program.get().refused(format_args!(
                    "enable flag {flag:?} would be this program's {}th; a program names at most \
                     {FRAME_PROGRAM_DELTA_ENABLE_BITS}",
                    FRAME_PROGRAM_DELTA_ENABLE_BITS + 1
                )))
            }
            None => Ok(recording.enable_flags.len()),
        }
    }

    /// Finish the pass the list recorded last, of `kind`: `finish` writes
    /// what it adds to its wire entry, then the entry names `enable_bit` and
    /// the values `slots` it takes per frame, each by its number among the
    /// program's per-frame values.
    fn finish_the_last_pass<'py>(
        &self,
        python: Python<'py>,
        kind: PassKind,
        enable_bit: Option<usize>,
        slots: &mut Vec<SlotTakenByAPass>,
        finish: impl FnOnce(&Bound<'py, PyDict>, &mut Vec<SlotTakenByAPass>) -> PyResult<()>,
    ) -> PyResult<()> {
        let entry = self
            .list
            .get()
            .wire_entry_of_the_last_pass(python)
            .ok_or_else(|| PyRuntimeError::new_err("the pass list recorded no pass"))?;
        finish(&entry, slots)?;
        if let Some(bit) = enable_bit {
            entry.set_item("enable_bit", bit)?;
        }
        if !slots.is_empty() {
            let wire_slots = {
                let mut recording = self.recording.lock();
                wire_slots_of(
                    python,
                    kind,
                    slots,
                    &mut recording.per_frame_value_numbering,
                )?
            };
            entry.set_item("slots", wire_slots)?;
        }
        Ok(())
    }
}

/// The number the wire names each per-frame value of a program by: one for
/// each declared value and the bytes it is declared with, in the order the
/// passes' wire entries first name them, so every pass taking a value
/// declared with the same bytes names one number the engine lays out once,
/// and a value of draw counts each draw declares with counts of its own is
/// laid out once for each. A number once given is kept for the program's
/// every later pass.
#[derive(Default)]
pub(crate) struct PerFrameValueNumbering {
    numbered: Vec<(usize, Vec<u8>)>,
}

impl PerFrameValueNumbering {
    /// How many values are numbered.
    fn len(&self) -> usize {
        self.numbered.len()
    }

    /// Forget every value numbered after the first `numbered`, as a pass
    /// refused once it named them leaves the declaration as it was.
    fn truncate(&mut self, numbered: usize) {
        self.numbered.truncate(numbered);
    }

    /// The number of the value `taken` reads, numbering it next where no
    /// pass before named it; refused past the values a `u32` numbers.
    fn number_of(&mut self, taken: &SlotTakenByAPass) -> PyResult<u32> {
        let place = match self
            .numbered
            .iter()
            .position(|(declared_value_index, initial)| {
                *declared_value_index == taken.declared_value_index && *initial == taken.initial
            }) {
            Some(place) => place,
            None => {
                self.numbered
                    .push((taken.declared_value_index, taken.initial.clone()));
                self.numbered.len() - 1
            }
        };
        u32::try_from(place).map_err(|_| {
            PyValueError::new_err(format!(
                "this program would take a per-frame value numbered {place}, past the values a \
                 delta's layout numbers"
            ))
        })
    }
}

/// The `slots` a pass of `kind` takes per frame, as its wire entry names
/// them: each by the number `numbered` gives the value it reads, numbered
/// in the order the wire names them.
fn wire_slots_of<'py>(
    python: Python<'py>,
    kind: PassKind,
    slots: &[SlotTakenByAPass],
    numbered: &mut PerFrameValueNumbering,
) -> PyResult<Bound<'py, PyDict>> {
    let wire_slots = PyDict::new(python);
    let number_of = |wanted: &SlotOfAPass, numbered: &mut PerFrameValueNumbering| {
        slots
            .iter()
            .find(|taken| taken.slot == *wanted)
            .map(|taken| numbered.number_of(taken))
            .transpose()
    };
    if let Some(value) = number_of(&SlotOfAPass::PushConstants, numbered)? {
        wire_slots.set_item("push_constants", value)?;
    }
    if kind == PassKind::Draw {
        let uniform_buffers = PyList::empty(python);
        for taken in slots {
            if let SlotOfAPass::UniformBuffer(name) = &taken.slot {
                let uniform_buffer = PyDict::new(python);
                uniform_buffer.set_item("name", name)?;
                uniform_buffer.set_item("per_frame_value_number", numbered.number_of(taken)?)?;
                if !taken.patched_at_offsets.is_empty() {
                    let patched_at_offsets = PyDict::new(python);
                    patched_at_offsets.set_item("offsets", taken.patched_at_offsets.clone())?;
                    patched_at_offsets.set_item("bytes", taken.initial.len())?;
                    uniform_buffer.set_item("patched_at_offsets", patched_at_offsets)?;
                }
                uniform_buffers.append(uniform_buffer)?;
            }
        }
        if !uniform_buffers.is_empty() {
            wire_slots.set_item("uniform_buffers", uniform_buffers)?;
        }
        if let Some(value) = number_of(&SlotOfAPass::DrawCounts, numbered)? {
            wire_slots.set_item("draw_counts", value)?;
        }
        if let Some(value) = number_of(&SlotOfAPass::ViewportScissor, numbered)? {
            wire_slots.set_item("viewport_scissor", value)?;
        }
    } else if let Some(value) = number_of(&SlotOfAPass::GroupCount, numbered)? {
        wire_slots.set_item("group_count", value)?;
    }
    Ok(wire_slots)
}

/// The wire's choice of the binding `name`'s element `element`.
fn a_binding_chosen<'py>(
    python: Python<'py>,
    name: &str,
    element: usize,
) -> PyResult<Bound<'py, PyAny>> {
    let binding = PyDict::new(python);
    binding.set_item("name", name)?;
    binding.set_item("element", element)?;
    let chooses = PyDict::new(python);
    chooses.set_item("binding", binding)?;
    Ok(chooses.into_any())
}
