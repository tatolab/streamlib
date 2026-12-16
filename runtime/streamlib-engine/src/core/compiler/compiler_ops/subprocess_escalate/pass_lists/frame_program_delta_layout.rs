// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a retained frame program's per-frame values and selector choices are
//! laid out in a delta's arena, laid out once as the program is declared,
//! and read back out of each delta's arena into the values of its tick.

use std::collections::HashMap;
use std::sync::Arc;

use super::frame_program_resolved::{
    DispatchValuesForOneTick, DrawValuesForOneTick, PassValuesForOneTick,
    UniformBufferBytesForOneTick,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::PerFrameValueNumber;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseFrameProgramSelectorSlot, EscalateResponseFrameProgramSlot,
    EscalateResponseFrameProgramSlotKind,
};
use crate::core::error::{Error, Result};
use crate::core::rhi::{ScissorRect, Viewport};
use crate::iceoryx2::{
    FRAME_PROGRAM_DELTA_ARENA_BYTES, FRAME_PROGRAM_DELTA_ARENA_VALUE_ALIGNMENT_BYTES,
    FRAME_PROGRAM_DRAW_COUNTS_BYTES, FRAME_PROGRAM_GROUP_COUNT_BYTES,
    FRAME_PROGRAM_VIEWPORT_SCISSOR_BYTES, FrameProgramArenaValue, FrameProgramDrawCounts,
    FrameProgramGroupCount, FrameProgramViewportScissor,
};

/// The version of the rules this module packs each value by, which a delta
/// names in its `layout_version`.
pub(in super::super) const FRAME_PROGRAM_DELTA_LAYOUT_VERSION: u32 = 2;

/// The candidates a selector's choice numbers: one byte's worth.
const CANDIDATES_ONE_CHOICE_NUMBERS: usize = u8::MAX as usize + 1;

/// What one per-frame value of a pass is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum PerFrameValueKind {
    /// The push constants of a draw or a dispatch.
    PushConstants,
    /// A draw's uniform buffer, by the name and the binding the shaders
    /// declare it at: the whole of it, or, at the offsets
    /// `patched_at_offsets` names, a value written into the bytes it was
    /// declared with.
    UniformBuffer {
        name: String,
        binding: u32,
        patched_at_offsets: Option<Arc<[u32]>>,
    },
    DrawCounts,
    ViewportScissor,
    GroupCount,
}

impl PerFrameValueKind {
    /// How a refusal names this value.
    fn named(&self) -> String {
        match self {
            Self::PushConstants => "push constants".to_string(),
            Self::UniformBuffer {
                name,
                patched_at_offsets: None,
                ..
            } => format!("uniform buffer `{name}`"),
            Self::UniformBuffer {
                name,
                patched_at_offsets: Some(_),
                ..
            } => format!("value patched into uniform buffer `{name}`"),
            Self::DrawCounts => "draw counts".to_string(),
            Self::ViewportScissor => "viewport and scissor".to_string(),
            Self::GroupCount => "group counts".to_string(),
        }
    }

    /// The push constants of a kernel whose push constants are
    /// `push_constant_size` bytes, read from the per-frame value numbered
    /// `per_frame_value_number`; `None` where a pass takes them not per frame.
    pub(in super::super) fn push_constants(
        per_frame_value_number: Option<PerFrameValueNumber>,
        push_constant_size: u32,
    ) -> Option<PerFrameValueOfAPass> {
        per_frame_value_number.map(|per_frame_value_number| PerFrameValueOfAPass {
            per_frame_value_number,
            kind: Self::PushConstants,
            size: push_constant_size,
        })
    }

    /// This value, of a kind that fixes its size, read from the per-frame
    /// value numbered `per_frame_value_number`; `None` where a pass takes it
    /// not per frame, and for push constants and a uniform buffer, whose
    /// kernel sizes them.
    pub(in super::super) fn fixed(
        self,
        per_frame_value_number: Option<PerFrameValueNumber>,
    ) -> Option<PerFrameValueOfAPass> {
        let size = match self {
            Self::DrawCounts => FRAME_PROGRAM_DRAW_COUNTS_BYTES,
            Self::ViewportScissor => FRAME_PROGRAM_VIEWPORT_SCISSOR_BYTES,
            Self::GroupCount => FRAME_PROGRAM_GROUP_COUNT_BYTES,
            Self::PushConstants | Self::UniformBuffer { .. } => return None,
        };
        per_frame_value_number.map(|per_frame_value_number| PerFrameValueOfAPass {
            per_frame_value_number,
            kind: self,
            size: size as u32,
        })
    }

    /// What a value of this kind holds, which every pass reading one value
    /// takes it as: bytes, for push constants and a uniform buffer alike,
    /// or the one value of a kind that fixes its size.
    fn holds(&self) -> &'static str {
        match self {
            Self::PushConstants | Self::UniformBuffer { .. } => "bytes",
            Self::DrawCounts => "draw counts",
            Self::ViewportScissor => "a viewport and scissor",
            Self::GroupCount => "group counts",
        }
    }
}

/// One per-frame value of a pass: the number of the value the declaration
/// names it reads, what the pass takes it as, and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct PerFrameValueOfAPass {
    pub(in super::super) per_frame_value_number: PerFrameValueNumber,
    pub(in super::super) kind: PerFrameValueKind,
    pub(in super::super) size: u32,
}

/// Whether the pass taking a value draws or dispatches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum PassTakingValues {
    Draw,
    Dispatch,
}

/// One per-frame value of one pass, before it is laid out: the pass, by its
/// place and its name, the number of the value it reads, what the pass
/// takes it as, and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct PerFrameValueToLayOut {
    pub(in super::super) pass: usize,
    pub(in super::super) pass_name: String,
    pub(in super::super) taken_by: PassTakingValues,
    pub(in super::super) per_frame_value_number: PerFrameValueNumber,
    pub(in super::super) kind: PerFrameValueKind,
    pub(in super::super) size: u32,
}

/// One per-frame value laid out in the arena.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct PerFrameValueLaidOut {
    /// The pass, by its place in the program.
    pub(in super::super) pass: u32,
    pub(in super::super) taken_by: PassTakingValues,
    pub(in super::super) kind: PerFrameValueKind,
    pub(in super::super) offset: u32,
    pub(in super::super) size: u32,
}

/// One selector's choice laid out in the arena: the byte it is at, and how
/// many candidates it chooses among.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct SelectorChoiceLaidOut {
    pub(in super::super) name: String,
    pub(in super::super) offset: u32,
    pub(in super::super) candidates: u32,
}

/// How a program's delta lays out its arena: each per-frame value at an
/// offset aligned to [`FRAME_PROGRAM_DELTA_ARENA_VALUE_ALIGNMENT_BYTES`], in
/// the program's order, once however many passes read it, then each
/// selector's choice, one byte each. `values` holds one entry for each pass
/// reading a value, at the value's one offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct FrameProgramDeltaLayout {
    pub(in super::super) values: Vec<PerFrameValueLaidOut>,
    pub(in super::super) selectors: Vec<SelectorChoiceLaidOut>,
    pub(in super::super) arena_bytes: u32,
}

/// A value as the first pass reading it laid it out: that pass, by its
/// place and its name, where the value is, its bytes, and what it holds and
/// is named as, which every later pass reading it is checked against.
struct ValueLaidOutFirst {
    pass: u32,
    pass_name: String,
    offset: u32,
    size: u32,
    holds: &'static str,
    named: String,
}

/// How a refusal names the pass at `place` named `name`.
fn the_pass(place: impl std::fmt::Display, name: &str) -> String {
    if name.is_empty() {
        format!("pass {place}")
    } else {
        format!("pass `{name}` (pass {place})")
    }
}

/// Lay out `values` and the choice of each of `selectors`, by its name and
/// how many candidates it chooses among, in a delta's arena: each value by
/// its number once, at the place the first pass reading it lays it out, and
/// every later pass reading that number at the same offset. Refused, naming
/// the value and its pass or the selector, for one that ends past the
/// arena's [`FRAME_PROGRAM_DELTA_ARENA_BYTES`] or whose pass's place is past
/// what a `u32` numbers, for a selector choosing among more candidates than
/// one byte numbers, and, naming both passes, for a value two passes read at
/// two sizes or as two kinds.
pub(in super::super) fn lay_out_the_arena(
    values: Vec<PerFrameValueToLayOut>,
    selectors: Vec<(String, usize)>,
) -> Result<FrameProgramDeltaLayout> {
    let arena_bytes = FRAME_PROGRAM_DELTA_ARENA_BYTES as u64;
    let alignment = FRAME_PROGRAM_DELTA_ARENA_VALUE_ALIGNMENT_BYTES as u64;
    let mut next_offset: u64 = 0;
    let mut laid_out = Vec::with_capacity(values.len());
    // Each value laid out so far, by its number, as the first pass reading
    // it laid it out.
    let mut values_laid_out: HashMap<PerFrameValueNumber, ValueLaidOutFirst> = HashMap::new();
    for PerFrameValueToLayOut {
        pass,
        pass_name,
        taken_by,
        per_frame_value_number,
        kind,
        size,
    } in values
    {
        let Ok(pass_place) = u32::try_from(pass) else {
            return Err(Error::GpuError(format!(
                "the per-frame {} of {} is of a pass past the places a reply numbers",
                kind.named(),
                the_pass(pass, &pass_name)
            )));
        };
        if let Some(first) = values_laid_out.get(&per_frame_value_number) {
            if first.size != size || first.holds != kind.holds() {
                return Err(Error::GpuError(format!(
                    "{} reads per-frame value {per_frame_value_number} as {size} bytes of {} for \
                     its {}, and {} as {} bytes of {} for its {}; every pass reads one value at \
                     one size, as one kind",
                    the_pass(pass, &pass_name),
                    kind.holds(),
                    kind.named(),
                    the_pass(first.pass, &first.pass_name),
                    first.size,
                    first.holds,
                    first.named
                )));
            }
            laid_out.push(PerFrameValueLaidOut {
                pass: pass_place,
                taken_by,
                kind,
                offset: first.offset,
                size,
            });
            continue;
        }
        let offset = next_offset.next_multiple_of(alignment);
        let end = offset + u64::from(size);
        if end > arena_bytes {
            return Err(Error::GpuError(format!(
                "the per-frame {} of {}, {size} bytes at byte {offset}, ends at byte {end}, past \
                 the {arena_bytes} bytes of a delta's arena",
                kind.named(),
                the_pass(pass, &pass_name)
            )));
        }
        values_laid_out.insert(
            per_frame_value_number,
            ValueLaidOutFirst {
                pass: pass_place,
                pass_name,
                // Below the arena's bytes, which a u32 counts.
                offset: offset as u32,
                size,
                holds: kind.holds(),
                named: kind.named(),
            },
        );
        laid_out.push(PerFrameValueLaidOut {
            pass: pass_place,
            taken_by,
            kind,
            // Below the arena's bytes, which a u32 counts.
            offset: offset as u32,
            size,
        });
        next_offset = end;
    }
    let mut selectors_laid_out = Vec::with_capacity(selectors.len());
    for (name, candidates) in selectors {
        if candidates > CANDIDATES_ONE_CHOICE_NUMBERS {
            return Err(Error::GpuError(format!(
                "selector `{name}` chooses among {candidates} candidates; a delta's choice is \
                 one byte, which numbers {CANDIDATES_ONE_CHOICE_NUMBERS}"
            )));
        }
        let offset = next_offset;
        if offset >= arena_bytes {
            return Err(Error::GpuError(format!(
                "the choice of selector `{name}`, at byte {offset}, is past the {arena_bytes} \
                 bytes of a delta's arena"
            )));
        }
        selectors_laid_out.push(SelectorChoiceLaidOut {
            name,
            offset: offset as u32,
            candidates: candidates as u32,
        });
        next_offset += 1;
    }
    Ok(FrameProgramDeltaLayout {
        values: laid_out,
        selectors: selectors_laid_out,
        arena_bytes: next_offset as u32,
    })
}

/// A value of a pass that is not within the arena a tick hands over, which
/// a delta of the layout's arena bytes never lays out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct ValueNotWithinTheArena;

impl FrameProgramDeltaLayout {
    /// The values each pass runs with for one tick, borrowed from `arena`,
    /// by the place of each of the program's `passes`; refused where a value
    /// laid out does not end within `arena`, or names a pass past `passes`.
    pub(in super::super) fn values_of_the_arena<'arena>(
        &self,
        arena: &'arena [u8],
        passes: usize,
    ) -> std::result::Result<Vec<Option<PassValuesForOneTick<'arena>>>, ValueNotWithinTheArena>
    {
        let mut values_by_pass: Vec<Option<PassValuesForOneTick<'arena>>> = Vec::new();
        values_by_pass.resize_with(passes, || None);
        for value in &self.values {
            let offset = value.offset as usize;
            let bytes = || {
                arena
                    .get(offset..offset + value.size as usize)
                    .ok_or(ValueNotWithinTheArena)
            };
            let pass_values = values_by_pass
                .get_mut(value.pass as usize)
                .ok_or(ValueNotWithinTheArena)?
                .get_or_insert_with(|| match value.taken_by {
                    PassTakingValues::Draw => {
                        PassValuesForOneTick::Draw(DrawValuesForOneTick::default())
                    }
                    PassTakingValues::Dispatch => {
                        PassValuesForOneTick::Dispatch(DispatchValuesForOneTick::default())
                    }
                });
            match (pass_values, &value.kind) {
                (PassValuesForOneTick::Draw(draw), PerFrameValueKind::PushConstants) => {
                    draw.push_constants = Some(bytes()?);
                }
                (PassValuesForOneTick::Dispatch(dispatch), PerFrameValueKind::PushConstants) => {
                    dispatch.push_constants = Some(bytes()?);
                }
                (
                    PassValuesForOneTick::Draw(draw),
                    PerFrameValueKind::UniformBuffer {
                        binding,
                        patched_at_offsets,
                        ..
                    },
                ) => {
                    draw.uniform_buffers.push(UniformBufferBytesForOneTick {
                        binding: *binding,
                        bytes: bytes()?,
                        patched_at_offsets: patched_at_offsets.clone(),
                    });
                }
                (PassValuesForOneTick::Draw(draw), PerFrameValueKind::DrawCounts) => {
                    draw.draw_counts = Some(
                        FrameProgramDrawCounts::read_from_the_arena(arena, offset)
                            .ok_or(ValueNotWithinTheArena)?,
                    );
                }
                (PassValuesForOneTick::Draw(draw), PerFrameValueKind::ViewportScissor) => {
                    let read = FrameProgramViewportScissor::read_from_the_arena(arena, offset)
                        .ok_or(ValueNotWithinTheArena)?;
                    draw.viewport_and_scissor = Some((
                        Viewport {
                            x: read.viewport_x,
                            y: read.viewport_y,
                            width: read.viewport_width,
                            height: read.viewport_height,
                            min_depth: read.viewport_min_depth,
                            max_depth: read.viewport_max_depth,
                        },
                        ScissorRect {
                            x: read.scissor_x,
                            y: read.scissor_y,
                            width: read.scissor_width,
                            height: read.scissor_height,
                        },
                    ));
                }
                (PassValuesForOneTick::Dispatch(dispatch), PerFrameValueKind::GroupCount) => {
                    let FrameProgramGroupCount { x, y, z } =
                        FrameProgramGroupCount::read_from_the_arena(arena, offset)
                            .ok_or(ValueNotWithinTheArena)?;
                    dispatch.group_count = Some([x, y, z]);
                }
                // Each value was laid out for the kind of pass that takes it.
                (PassValuesForOneTick::Dispatch(_), _) | (PassValuesForOneTick::Draw(_), _) => {}
            }
        }
        Ok(values_by_pass)
    }

    /// The candidate each selector chooses in `arena`, by its index among the
    /// selector's candidates, in the program's order: the bytes after every
    /// value; refused where they do not end within `arena`.
    pub(in super::super) fn choices_of_the_arena<'arena>(
        &self,
        arena: &'arena [u8],
    ) -> std::result::Result<&'arena [u8], ValueNotWithinTheArena> {
        let Some(first) = self.selectors.first() else {
            return Ok(&[]);
        };
        let first = first.offset as usize;
        arena
            .get(first..first + self.selectors.len())
            .ok_or(ValueNotWithinTheArena)
    }

    /// Each value laid out as a declaration's reply names it.
    pub(in super::super) fn slots_of_the_reply(&self) -> Vec<EscalateResponseFrameProgramSlot> {
        self.values
            .iter()
            .map(|value| {
                let (kind, uniform_buffer) = match &value.kind {
                    PerFrameValueKind::PushConstants => {
                        (EscalateResponseFrameProgramSlotKind::PushConstants, None)
                    }
                    PerFrameValueKind::UniformBuffer { name, .. } => (
                        EscalateResponseFrameProgramSlotKind::UniformBuffer,
                        Some(name.clone()),
                    ),
                    PerFrameValueKind::DrawCounts => {
                        (EscalateResponseFrameProgramSlotKind::DrawCounts, None)
                    }
                    PerFrameValueKind::ViewportScissor => {
                        (EscalateResponseFrameProgramSlotKind::ViewportScissor, None)
                    }
                    PerFrameValueKind::GroupCount => {
                        (EscalateResponseFrameProgramSlotKind::GroupCount, None)
                    }
                };
                EscalateResponseFrameProgramSlot {
                    pass: value.pass,
                    kind,
                    uniform_buffer,
                    offset: value.offset,
                    size: value.size,
                }
            })
            .collect()
    }

    /// Each selector's choice laid out as a declaration's reply names it.
    pub(in super::super) fn selectors_of_the_reply(
        &self,
    ) -> Vec<EscalateResponseFrameProgramSelectorSlot> {
        self.selectors
            .iter()
            .map(|selector| EscalateResponseFrameProgramSelectorSlot {
                name: selector.name.clone(),
                offset: selector.offset,
                candidates: selector.candidates,
            })
            .collect()
    }
}
