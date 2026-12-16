// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A retained declaration's reply as this helper reads it, and the arena it
//! lays out: where each value the declaration names lives, each selector's
//! choice, and the bytes every value holds until a frame sets it.

use pyo3::prelude::*;
use streamlib::sdk::iceoryx2::{
    FRAME_PROGRAM_DELTA_ARENA_BYTES, FRAME_PROGRAM_DELTA_HISTORIES, FrameProgramChannelServiceNames,
};

use super::PlaceInTheArena;
use super::declaration::{SlotOfAPass, SlotTakenByAPass};

/// One value the reply lays out: the pass, which of its values, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlotLaidOut {
    pub(crate) pass: usize,
    pub(crate) slot: SlotOfAPass,
    pub(crate) offset: u32,
    pub(crate) size: u32,
}

/// One selector's choice as the reply lays it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SelectorLaidOut {
    pub(crate) name: String,
    pub(crate) offset: u32,
    pub(crate) candidates: u32,
}

/// The `frame_program` a retained declaration's reply carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RetainedDeclarationReplied {
    pub(crate) program_id: u64,
    pub(crate) epoch: u32,
    pub(crate) layout_version: u32,
    pub(crate) arena_bytes: u32,
    pub(crate) slots: Vec<SlotLaidOut>,
    pub(crate) selectors: Vec<SelectorLaidOut>,
    pub(crate) histories: Vec<String>,
    pub(crate) imports: Vec<u32>,
    pub(crate) channel: Option<FrameProgramChannelServiceNames>,
}

impl RetainedDeclarationReplied {
    /// The `frame_program` of `reply`.
    pub(crate) fn of_the_reply(reply: &Bound<'_, PyAny>) -> PyResult<Self> {
        let program = reply.get_item("frame_program")?;
        let field = |name: &str| program.get_item(name);
        let mut slots = Vec::new();
        for slot in field("slots")?.try_iter()? {
            let slot = slot?;
            let kind: String = slot.get_item("kind")?.extract()?;
            let slot_of_a_pass = match kind.as_str() {
                "push_constants" => SlotOfAPass::PushConstants,
                "uniform_buffer" => {
                    SlotOfAPass::UniformBuffer(slot.get_item("uniform_buffer")?.extract()?)
                }
                "draw_counts" => SlotOfAPass::DrawCounts,
                "viewport_scissor" => SlotOfAPass::ViewportScissor,
                "group_count" => SlotOfAPass::GroupCount,
                unknown => {
                    return Err(pyo3::exceptions::PyRuntimeError::new_err(format!(
                        "the engine laid out a per-frame value of kind {unknown:?}, which this \
                         helper does not know"
                    )));
                }
            };
            slots.push(SlotLaidOut {
                pass: slot.get_item("pass")?.extract()?,
                slot: slot_of_a_pass,
                offset: slot.get_item("offset")?.extract()?,
                size: slot.get_item("size")?.extract()?,
            });
        }
        let mut selectors = Vec::new();
        for selector in field("selectors")?.try_iter()? {
            let selector = selector?;
            selectors.push(SelectorLaidOut {
                name: selector.get_item("name")?.extract()?,
                offset: selector.get_item("offset")?.extract()?,
                candidates: selector.get_item("candidates")?.extract()?,
            });
        }
        let named = |name: &str| -> PyResult<Option<String>> {
            match program.get_item(name) {
                Ok(named) if !named.is_none() => Ok(Some(named.extract()?)),
                _ => Ok(None),
            }
        };
        let channel = match (named("delta_service_name")?, named("answer_service_name")?) {
            (Some(delta), Some(answer)) => Some(FrameProgramChannelServiceNames { delta, answer }),
            _ => None,
        };
        Ok(Self {
            program_id: field("program_id")?.extract()?,
            epoch: field("epoch")?.extract()?,
            layout_version: field("layout_version")?.extract()?,
            arena_bytes: field("arena_bytes")?.extract()?,
            slots,
            selectors,
            histories: field("histories")?.extract()?,
            imports: field("imports")?.extract()?,
            channel,
        })
    }
}

/// Where each value and selector of a declaration lives in its deltas'
/// arena, and the arena every value's first bytes fill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ArenaLaidOut {
    /// Each value's places, each once however many passes read it there, by
    /// its place among the declaration's values.
    pub(crate) value_places: Vec<Vec<PlaceInTheArena>>,
    /// Each selector's choice's byte, by its place among the declaration's.
    pub(crate) selector_offsets: Vec<u32>,
    /// The arena's bytes, each value's initial bytes at each of its places
    /// and every selector choosing its first candidate.
    pub(crate) initial_arena: Vec<u8>,
}

/// How a refusal names a slot of a pass.
fn named(slot: &SlotOfAPass) -> String {
    match slot {
        SlotOfAPass::PushConstants => "push constants".to_string(),
        SlotOfAPass::UniformBuffer(name) => format!("uniform buffer `{name}`"),
        SlotOfAPass::DrawCounts => "draw counts".to_string(),
        SlotOfAPass::ViewportScissor => "viewport and scissor".to_string(),
        SlotOfAPass::GroupCount => "group counts".to_string(),
    }
}

/// Lay out `values`, each value of the declaration by its name, of
/// `slots_taken` and of `selectors`, by name, in the arena `replied` lays
/// out. Refused where the reply lays out a value no pass takes, leaves out
/// one a pass takes, sizes one other than its bytes, or names a selector
/// differently; and for an arena past a delta's, or more temporal
/// histories than a delta resets.
pub(crate) fn lay_out_the_arena(
    replied: &RetainedDeclarationReplied,
    values: &[String],
    slots_taken: &[SlotTakenByAPass],
    selectors: &[String],
) -> Result<ArenaLaidOut, String> {
    let arena_bytes = replied.arena_bytes as usize;
    if arena_bytes > FRAME_PROGRAM_DELTA_ARENA_BYTES {
        return Err(format!(
            "the engine laid out an arena of {arena_bytes} bytes, past the \
             {FRAME_PROGRAM_DELTA_ARENA_BYTES} of a delta"
        ));
    }
    if replied.histories.len() > FRAME_PROGRAM_DELTA_HISTORIES {
        return Err(format!(
            "the engine names {} temporal histories, past the {FRAME_PROGRAM_DELTA_HISTORIES} a \
             delta resets",
            replied.histories.len()
        ));
    }
    let mut initial_arena = vec![0u8; arena_bytes];
    let mut value_places = vec![Vec::<PlaceInTheArena>::new(); values.len()];
    for laid_out in &replied.slots {
        let Some(taken) = slots_taken
            .iter()
            .find(|taken| taken.pass == laid_out.pass && taken.slot == laid_out.slot)
        else {
            return Err(format!(
                "the engine laid out the per-frame {} of pass {}, which no value of this \
                 declaration names",
                named(&laid_out.slot),
                laid_out.pass
            ));
        };
        let value_name = values
            .get(taken.declared_value_index)
            .map_or("", String::as_str);
        if taken.initial.len() != laid_out.size as usize {
            return Err(format!(
                "per-frame value {value_name:?} holds {} bytes, and the engine lays out {} for \
                 the {} of pass {}",
                taken.initial.len(),
                laid_out.size,
                named(&laid_out.slot),
                laid_out.pass
            ));
        }
        let start = laid_out.offset as usize;
        let Some(place) = initial_arena.get_mut(start..start + taken.initial.len()) else {
            return Err(format!(
                "the engine laid out the per-frame {} of pass {} past the arena's {arena_bytes} \
                 bytes",
                named(&laid_out.slot),
                laid_out.pass
            ));
        };
        place.copy_from_slice(&taken.initial);
        let place = PlaceInTheArena {
            offset: laid_out.offset,
            size: laid_out.size,
        };
        // Several passes reading one value read it at one place, which a
        // frame writes once.
        if let Some(places) = value_places.get_mut(taken.declared_value_index)
            && !places.contains(&place)
        {
            places.push(place);
        }
    }
    if let Some(left_out) = slots_taken.iter().find(|taken| {
        !replied
            .slots
            .iter()
            .any(|laid_out| laid_out.pass == taken.pass && laid_out.slot == taken.slot)
    }) {
        return Err(format!(
            "the engine laid out no place for the per-frame {} of pass {}",
            named(&left_out.slot),
            left_out.pass
        ));
    }
    let mut selector_offsets = Vec::with_capacity(selectors.len());
    for (declared, laid_out) in selectors.iter().zip(&replied.selectors) {
        if *declared != laid_out.name || laid_out.offset as usize >= arena_bytes {
            return Err(format!(
                "the engine laid out selector {:?} where this declaration names {declared:?}",
                laid_out.name
            ));
        }
        selector_offsets.push(laid_out.offset);
    }
    if selectors.len() != replied.selectors.len() {
        return Err(format!(
            "the engine laid out {} selectors, and this declaration names {}",
            replied.selectors.len(),
            selectors.len()
        ));
    }
    Ok(ArenaLaidOut {
        value_places,
        selector_offsets,
        initial_arena,
    })
}
