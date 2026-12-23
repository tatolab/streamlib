// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A declaration sent: its passes' resources numbered, its selectors and the
//! fallback of each previous view named by those numbers, the
//! `declare_frame_program` naming the program sent, and its reply's layout
//! kept with the channel its frames' deltas travel.

use std::sync::Arc;

use parking_lot::Mutex;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use streamlib::sdk::iceoryx2::FrameProgramPassEnableBits;

use super::declaration::{
    DeclarationRecording, HistoryFallback, PythonFrameProgramDeclaration, WhenNeverWritten,
};
use super::frames_named_for_one_import::FramesNamedForOneImport;
use super::layout::{ArenaLaidOut, RetainedDeclarationReplied, lay_out_the_arena};
use super::{
    FrameProgramDeclared, FrameProgramValuesHeld, FramesTheLatestFrameExported, PythonFrameProgram,
    SelectorOfTheDeclaration,
};
use crate::python_helper_process_pixel_exchange::{
    PassesWithTheirResourcesNumbered, ResourcesNumbered, passes_with_their_resources_numbered,
};
use crate::python_node_context::pass_list::{
    RecordedForAFrameProgram, named_by_the_engine, refuse_any_released_kernel, wire_entries_of,
};

/// The place among a declaration's resources of what `named` names, as its
/// passes, selectors and imports were numbered.
fn place_of(named_by: &[String], named: &str) -> Option<usize> {
    named_by.iter().position(|known| known == named)
}

impl PythonFrameProgram {
    /// Send `declaration`, which recorded `recording` and, through its pass
    /// list, `recorded`, and keep what its reply lays out as the declaration
    /// this program's frames run from the next one on. A refusal raises
    /// `FrameProgramRefused` naming the program, and the program keeps the
    /// declaration it had.
    pub(super) fn send_a_declaration(
        &self,
        python: Python<'_>,
        declaration: &PythonFrameProgramDeclaration,
        recording: DeclarationRecording,
        recorded: RecordedForAFrameProgram,
    ) -> PyResult<()> {
        self.refuse_a_selector_naming_nothing(&recording)?;
        refuse_any_released_kernel(&recorded.passes)?;
        let numbered = self.number_the_resources(python, &recording, &recorded)?;
        self.name_each_history_fallback(python, &recording, &numbered)?;
        let op = self.declaration_op(python, declaration, &recording, &numbered)?;
        let replied = self.send_and_read_the_reply(python, &op)?;
        let laid_out = self.lay_out(&replied, &recording)?;
        self.keep_the_declaration(
            python,
            declaration,
            recording,
            recorded,
            numbered,
            replied,
            laid_out,
        )
    }

    /// Refuse a declaration naming a selector no binding or target names.
    fn refuse_a_selector_naming_nothing(&self, recording: &DeclarationRecording) -> PyResult<()> {
        for (selector, used) in recording.selectors.iter().zip(&recording.selector_uses) {
            if used.is_none() {
                return Err(self.refused(format_args!(
                    "selector {:?} is named by no binding or target; pass it where a binding or \
                     target of one pass takes a resource",
                    selector.get().name
                )));
            }
        }
        Ok(())
    }

    /// The passes `recorded` with every resource they, the selectors, the
    /// imports and the history fallbacks of `recording` name numbered.
    fn number_the_resources<'py>(
        &self,
        python: Python<'py>,
        recording: &DeclarationRecording,
        recorded: &RecordedForAFrameProgram,
    ) -> PyResult<PassesWithTheirResourcesNumbered<'py>> {
        let mut also_named: Vec<String> = recording
            .selectors
            .iter()
            .flat_map(|selector| selector.get().candidates.clone())
            .collect();
        also_named.extend(recording.imports.iter().cloned());
        also_named.extend(
            recording
                .history_fallbacks
                .iter()
                .map(|fallback| fallback.previous.clone()),
        );
        passes_with_their_resources_numbered(
            python,
            &wire_entries_of(python, &recorded.passes),
            &named_by_the_engine(python, &recorded.held_by_the_engine),
            &also_named,
            ResourcesNumbered::HeldByTheEngineFirst,
        )
    }

    /// Name on each previous view what it reads when never written, by the
    /// numbers its resources took.
    fn name_each_history_fallback(
        &self,
        python: Python<'_>,
        recording: &DeclarationRecording,
        numbered: &PassesWithTheirResourcesNumbered<'_>,
    ) -> PyResult<()> {
        for HistoryFallback { previous, reads } in &recording.history_fallbacks {
            let place = place_of(&numbered.named_by, previous)
                .ok_or_else(|| self.refused("a previous view is among no resource"))?;
            let when_never_written = PyDict::new(python);
            match reads {
                WhenNeverWritten::Clear(clear) => {
                    when_never_written.set_item("clear", clear.clone())?;
                }
                WhenNeverWritten::SelectorCandidate {
                    selector,
                    candidate,
                } => {
                    let selector = recording.selectors.get(*selector).ok_or_else(|| {
                        self.refused("a previous view reads through a selector it does not name")
                    })?;
                    let candidate = place_of(&numbered.named_by, candidate).ok_or_else(|| {
                        self.refused("a previous view reads a candidate among no resource")
                    })?;
                    let selector_candidate = PyDict::new(python);
                    selector_candidate.set_item("selector", &selector.get().name)?;
                    selector_candidate.set_item("resource", candidate)?;
                    when_never_written.set_item("selector_candidate", selector_candidate)?;
                }
            }
            numbered
                .resources
                .get_item(place)?
                .get_item("history")?
                .get_item("view")?
                .get_item("previous")?
                .set_item("when_never_written", when_never_written)?;
        }
        Ok(())
    }

    /// The `declare_frame_program` naming this program that `declaration`
    /// sends.
    fn declaration_op<'py>(
        &self,
        python: Python<'py>,
        declaration: &PythonFrameProgramDeclaration,
        recording: &DeclarationRecording,
        numbered: &PassesWithTheirResourcesNumbered<'py>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let selectors = PyList::empty(python);
        for (selector, used) in recording.selectors.iter().zip(&recording.selector_uses) {
            let Some(used) = used else {
                continue;
            };
            let selector = selector.get();
            let wire = PyDict::new(python);
            wire.set_item("name", &selector.name)?;
            wire.set_item("pass", used.pass)?;
            wire.set_item("chooses", used.chooses.bind(python))?;
            wire.set_item(
                "candidates",
                selector
                    .candidates
                    .iter()
                    .map(|candidate| {
                        place_of(&numbered.named_by, candidate)
                            .ok_or_else(|| self.refused("a candidate is among no resource"))
                    })
                    .collect::<PyResult<Vec<_>>>()?,
            )?;
            selectors.append(wire)?;
        }
        let op = PyDict::new(python);
        op.set_item("op", "declare_frame_program")?;
        op.set_item("program", &self.name)?;
        op.set_item("resources", &numbered.resources)?;
        op.set_item("passes", &numbered.passes)?;
        if !selectors.is_empty() {
            op.set_item("selectors", selectors)?;
        }
        if let Some((width, height)) = declaration.extent {
            let extent = PyDict::new(python);
            extent.set_item("width", width)?;
            extent.set_item("height", height)?;
            op.set_item("extent", extent)?;
        }
        Ok(op)
    }

    /// Send `op` and read the program its reply keeps.
    fn send_and_read_the_reply(
        &self,
        python: Python<'_>,
        op: &Bound<'_, PyDict>,
    ) -> PyResult<RetainedDeclarationReplied> {
        let reply = self
            .exchange_client()?
            .declare_a_retained_frame_program(python, op)
            .map_err(|refusal| {
                self.refused(format_args!("its declaration was refused: {refusal}"))
            })?;
        RetainedDeclarationReplied::of_the_reply(&reply).map_err(|unreadable| {
            self.refused(format_args!(
                "its declaration's reply did not read: {unreadable}"
            ))
        })
    }

    /// The arena `replied` lays out for the values and selectors of
    /// `recording`.
    fn lay_out(
        &self,
        replied: &RetainedDeclarationReplied,
        recording: &DeclarationRecording,
    ) -> PyResult<ArenaLaidOut> {
        let value_names: Vec<String> = recording
            .values
            .iter()
            .map(|value| value.name.clone())
            .collect();
        let selector_names: Vec<String> = recording
            .selectors
            .iter()
            .map(|selector| selector.get().name.clone())
            .collect();
        lay_out_the_arena(
            replied,
            &value_names,
            &recording.slots_taken,
            &selector_names,
        )
        .map_err(|refusal| self.refused(refusal))
    }

    /// Open the channel `replied` names and keep the declaration as the one
    /// this program's frames run, which exported nothing until a frame of it
    /// runs; refused as superseded where a later epoch of the program was
    /// kept while the channel was acquired.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one part of the declaration the program keeps"
    )]
    fn keep_the_declaration(
        &self,
        python: Python<'_>,
        declaration: &PythonFrameProgramDeclaration,
        recording: DeclarationRecording,
        recorded: RecordedForAFrameProgram,
        numbered: PassesWithTheirResourcesNumbered<'_>,
        replied: RetainedDeclarationReplied,
        laid_out: ArenaLaidOut,
    ) -> PyResult<()> {
        let Some(service_names) = replied.channel.clone() else {
            return Err(self.refused(
                "the engine opened this helper no shared-memory channel for its frame programs",
            ));
        };
        let channel = self
            .exchange_client()?
            .frame_program_channel_named(python, service_names)
            .map_err(|refusal| self.refused(refusal))?;
        #[cfg(test)]
        python.detach(|| self.while_the_next_declaration_is_kept.run_taken());
        let named_by = numbered.named_by;
        let import_slots = replied
            .imports
            .iter()
            .map(|place| {
                named_by.get(*place as usize).cloned().ok_or_else(|| {
                    self.refused(format_args!(
                        "the engine names resource {place} as an import, past the declaration's"
                    ))
                })
            })
            .collect::<PyResult<Arc<[String]>>>()?;
        let selectors = recording
            .selectors
            .iter()
            .zip(&laid_out.selector_offsets)
            .map(|(selector, offset)| {
                let selector = selector.get();
                SelectorOfTheDeclaration {
                    name: selector.name.clone(),
                    candidates: selector.candidates.clone(),
                    offset: *offset,
                }
            })
            .collect();
        let handles_each_frame_orders = recorded
            .passes
            .iter()
            .flat_map(|pass| &pass.bound_surface_handles)
            .chain(
                recording
                    .selectors
                    .iter()
                    .flat_map(|selector| &selector.get().candidate_handles),
            )
            .map(|handle| handle.clone_ref(python))
            .collect();
        let declared = FrameProgramDeclared {
            handles_each_frame_orders,
            declared_in: declaration.declared_in,
            channel,
            value_places: laid_out.value_places,
            selectors,
            enable_flags: recording.enable_flags,
            frames_named_for_each_import: Arc::new(Mutex::new(vec![
                FramesNamedForOneImport::default();
                import_slots.len()
            ])),
            import_slots,
            follows_an_extent: recording.follows_an_extent,
            pass_names: Arc::from(recording.pass_names),
            resources_named_by: Arc::from(named_by),
            textures_following_the_extent: recording
                .extent_rule_of_each_texture
                .into_iter()
                .filter_map(|(stand_in, shift)| Some((stand_in, shift?)))
                .collect(),
            held: FrameProgramValuesHeld {
                arena: laid_out.initial_arena,
                enabled: FrameProgramPassEnableBits::ALL,
                extent: declaration
                    .extent
                    .map_or([0, 0], |(width, height)| [width, height]),
            },
            held_by_the_engine: recorded.held_by_the_engine,
            recorded_passes: recorded.passes,
            replied,
        };
        let (program_id, epoch) = (declared.replied.program_id, declared.replied.epoch);
        let mut state = self.state.lock();
        let kept_since = state
            .declared
            .as_ref()
            .filter(|kept| kept.replied.program_id == program_id)
            .map(|kept| kept.replied.epoch)
            .filter(|kept_epoch| *kept_epoch > epoch);
        if let Some(kept_epoch) = kept_since {
            return Err(self.refused(format_args!(
                "its declaration of epoch {epoch} was superseded: epoch {kept_epoch} was kept \
                 while its reply was read, and the program runs that one"
            )));
        }
        state.declared = Some(declared);
        state.latest_exported = FramesTheLatestFrameExported::default();
        Ok(())
    }
}
