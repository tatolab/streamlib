// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame program as its declaration declares it, before any pass is
//! resolved: its resources, each pass's name and enable bit, the selectors
//! choosing among its resources and what each temporal history's previous
//! view reads before a frame writes it, each refused by name.

use std::collections::HashMap;

use super::super::clear_value_of_the_wire::clear_value_of_the_wire;
use super::resources_of_a_list::{
    ResourceDeclared, ResourceKnownAtDeclaration, declared_resources_of_a_list,
};
use super::transients_sharing_a_texture::hold_transients_no_two_passes_need_at_once_in_one_texture;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    ENABLE_BITS_OF_A_FRAME_PROGRAM, EscalateRequestBuildMeshesAgainPass, EscalateRequestCopyPass,
    EscalateRequestDeclareFrameProgram, EscalateRequestDispatchPass, EscalateRequestDrawPass,
    EscalateRequestExtent, EscalateRequestExtentRule, EscalateRequestFillMipChainPass,
    EscalateRequestFrameProgramResource, EscalateRequestFrameProgramSelector,
    EscalateRequestHistoryView, EscalateRequestHistoryWhenNeverWritten, EscalateRequestPass,
    EscalateRequestSelectorChooses,
};
use crate::core::context::pass_declaration::ClearValue;
use crate::core::error::{Error, Result};
use crate::iceoryx2::{
    FRAME_PROGRAM_ANSWER_EXPORTED_FRAMES, FRAME_PROGRAM_DELTA_HISTORIES,
    FRAME_PROGRAM_DELTA_IMPORTED_SLOTS,
};

/// A frame program as its declaration declares it: every resource declared,
/// every pass named, with the binding or target each selector chooses for
/// reading the selector's first candidate and each draw's render area come
/// to an extent, and every selector and history fallback checked against the
/// resources and passes it names.
pub(super) struct FrameProgramDeclared {
    /// The name a retained program is kept under; `None` for a one-shot.
    pub(super) program: Option<String>,
    /// The extent the textures and render areas following it come to.
    pub(super) extent: Option<EscalateRequestExtent>,
    pub(super) resources: Vec<ResourceDeclared>,
    pub(super) passes: Vec<PassDeclared>,
    pub(super) selectors: Vec<SelectorDeclared>,
    pub(super) history_fallbacks: Vec<TemporalHistoryFallback>,
    /// Each temporal history the program names, by name, in the order its
    /// resources first name it: the order a delta's reset bits number them.
    pub(super) histories: Vec<String>,
    /// The place in the program's resources of each imported slot and what
    /// every frame it reads is checked to be, in their order: the order a
    /// delta names their frames in.
    pub(super) imports: Vec<(u32, ResourceKnownAtDeclaration)>,
}

/// One pass as the program declares it, with the name it is refused under
/// and reports its GPU time by, and the enable bit that runs it.
pub(super) struct PassDeclared {
    pub(super) name: String,
    pub(super) enable_bit: Option<u32>,
    pub(super) pass: PassKindDeclared,
}

/// What one pass of a program is, by its kind, as the wire names it, a
/// draw with the extent its render area comes to.
pub(super) enum PassKindDeclared {
    Draw {
        draw: Box<EscalateRequestDrawPass>,
        render_area: EscalateRequestExtent,
    },
    Dispatch(EscalateRequestDispatchPass),
    Copy(EscalateRequestCopyPass),
    FillMipChain(EscalateRequestFillMipChainPass),
    BuildMeshesAgain(EscalateRequestBuildMeshesAgainPass),
}

impl PassKindDeclared {
    /// Every place in the program's resources this pass names: each binding,
    /// target and geometry buffer of a draw, each binding of a dispatch, a
    /// copy's two sides, the texture a mip-chain fill fills, and the scene and
    /// the corners a build of a scene's meshes names.
    pub(super) fn places_in_the_list_named(&self) -> Vec<u32> {
        match self {
            Self::Draw { draw, .. } => draw
                .bindings
                .iter()
                .map(|binding| binding.resource)
                .chain(draw.color_targets.iter().map(|target| target.resource))
                .chain(draw.depth_target.iter().map(|target| target.resource))
                .chain(draw.shading_rates.iter().map(|rates| rates.resource))
                .chain(draw.vertex_buffers.iter().map(|buffer| buffer.resource))
                .chain(draw.index_buffer.iter().map(|buffer| buffer.resource))
                .chain(draw.index_ranges.iter().map(|ranges| ranges.resource))
                .collect(),
            Self::Dispatch(dispatch) => dispatch
                .bindings
                .iter()
                .map(|binding| binding.resource)
                .collect(),
            Self::Copy(copy) => vec![copy.source, copy.destination],
            Self::FillMipChain(fill) => vec![fill.resource],
            Self::BuildMeshesAgain(build) => vec![build.scene, build.corners],
        }
    }

    /// The place in the program's resources the binding or target `chooses`
    /// names, as [`EscalateRequestSelectorChooses::place_it_chooses_among`]
    /// finds it; `None` for a pass that runs no kernel, which holds neither.
    fn place_a_selector_chooses(
        &mut self,
        chooses: &EscalateRequestSelectorChooses,
    ) -> Option<&mut u32> {
        match self {
            Self::Draw { draw, .. } => {
                let draw = draw.as_mut();
                chooses.place_it_chooses_among(
                    draw.bindings.iter_mut().map(|binding| {
                        (
                            binding.name.as_str(),
                            binding.element,
                            &mut binding.resource,
                        )
                    }),
                    draw.color_targets
                        .iter_mut()
                        .map(|target| &mut target.resource),
                    draw.depth_target
                        .as_mut()
                        .map(|target| &mut target.resource),
                )
            }
            Self::Dispatch(dispatch) => chooses.place_it_chooses_among(
                dispatch
                    .bindings
                    .iter_mut()
                    .map(|binding| (binding.name.as_str(), 0, &mut binding.resource)),
                std::iter::empty(),
                None,
            ),
            Self::Copy(_) | Self::FillMipChain(_) | Self::BuildMeshesAgain(_) => None,
        }
    }
}

/// One selector of a program: the binding or target of the pass at `pass`
/// it chooses for, and the places in the program's resources it chooses
/// among, its first candidate and those after it.
#[derive(Debug, Clone, PartialEq)]
pub(in super::super) struct SelectorDeclared {
    pub(in super::super) name: String,
    pub(in super::super) pass: usize,
    pub(in super::super) chooses: EscalateRequestSelectorChooses,
    pub(in super::super) first_candidate: u32,
    pub(in super::super) later_candidates: Vec<u32>,
}

impl SelectorDeclared {
    /// Every candidate of this selector, in its order.
    pub(in super::super) fn candidates(&self) -> Vec<u32> {
        std::iter::once(self.first_candidate)
            .chain(self.later_candidates.iter().copied())
            .collect()
    }

    /// The candidate at `index` among this selector's candidates; `None`
    /// past them.
    pub(in super::super) fn candidate_at(&self, index: u8) -> Option<u32> {
        match index {
            0 => Some(self.first_candidate),
            later => self.later_candidates.get(usize::from(later) - 1).copied(),
        }
    }

    /// Whether `resource` is a candidate of this selector.
    fn chooses_among(&self, resource: u32) -> bool {
        self.first_candidate == resource || self.later_candidates.contains(&resource)
    }
}

/// What the previous view of the temporal history `history`, at `resource`
/// in the program's resources, reads in a frame no frame before has written
/// it.
#[derive(Debug, Clone, PartialEq)]
pub(in super::super) struct TemporalHistoryFallback {
    pub(in super::super) resource: u32,
    pub(in super::super) history: String,
    pub(in super::super) when_never_written: WhenNeverWritten,
}

/// What a never-written previous view reads instead of itself.
#[derive(Debug, Clone, PartialEq)]
pub(in super::super) enum WhenNeverWritten {
    /// The texture cleared to this value.
    Clear(ClearValue),
    /// The candidate at `resource` of the selector at `selector` in the
    /// program's selectors, for each binding or target that selector chooses
    /// for.
    SelectorCandidate { selector: usize, resource: u32 },
}

/// The previous view at `resource` of the temporal history `history`,
/// whose texture is a depth texture where `is_depth`, with what it reads
/// when never written, as the wire names it, taken out of it.
struct PreviousViewOfTheWire {
    resource: u32,
    history: String,
    when_never_written: Option<EscalateRequestHistoryWhenNeverWritten>,
    is_depth: bool,
}

/// The name a pass is refused under and reports its GPU time by: the one the
/// helper gave it, else `kind N of this batch` for the Nth pass of its kind,
/// or nothing for a list of this one pass, whose caller wrote no list.
fn name_of_the_pass(
    given: Option<String>,
    kind: &str,
    of_its_kind: usize,
    passes: usize,
) -> String {
    match given {
        Some(name) => name,
        None if passes == 1 => String::new(),
        None => format!("{kind} {of_its_kind} of this batch"),
    }
}

/// How a refusal names the pass at `index` called `name`.
fn the_pass_called(index: usize, name: &str) -> String {
    if name.is_empty() {
        format!("pass {index}")
    } else {
        format!("pass `{name}`")
    }
}

/// The extent `rule`, the extent rule of `subject`, comes to in a program of
/// `extent`: its fixed extent, or `extent` with each side shifted right by
/// its shift and at least one pixel. Refused, naming `subject`, for a shift
/// past 31 bits, and for a rule following an extent the declaration does not
/// carry.
pub(super) fn extent_the_rule_comes_to(
    rule: EscalateRequestExtentRule,
    extent: Option<EscalateRequestExtent>,
    subject: std::fmt::Arguments<'_>,
) -> Result<EscalateRequestExtent> {
    match rule {
        EscalateRequestExtentRule::Fixed(fixed) => Ok(fixed),
        EscalateRequestExtentRule::OfTheExtent(shifted) => {
            let shift = shifted.shift;
            if shift >= u32::BITS {
                return Err(Error::GpuError(format!(
                    "{subject} follows the program's extent shifted right by {shift} bits; a \
                     shift is below {}",
                    u32::BITS
                )));
            }
            let extent = extent.ok_or_else(|| {
                Error::GpuError(format!(
                    "{subject} follows the program's extent, and the declaration carries no \
                     extent"
                ))
            })?;
            Ok(EscalateRequestExtent {
                width: (extent.width >> shift).max(1),
                height: (extent.height >> shift).max(1),
            })
        }
    }
}

/// Declare the frame program `request` declares, before any pass is
/// resolved. Refused for a one-shot naming an imported slot, which only a
/// retained program's delta names a frame for; for a retained program
/// naming a frame number, which runs no tick as it is declared, or more
/// passes, temporal histories, imported slots or exports than a delta and
/// its answer carry; for an extent holding no pixel, or one no texture or
/// render area follows; for any resource [`declared_resources_of_a_list`]
/// refuses; for a pass naming an enable bit past
/// [`ENABLE_BITS_OF_A_FRAME_PROGRAM`]; for a draw whose render area follows
/// an extent the declaration does not carry, or follows the extent and names
/// a viewport or a scissor; for a selector unnamed or named twice, choosing
/// for a pass, binding or target the program does not hold, choosing for one
/// another selector chooses for, or naming no candidate or one outside the
/// program's resources; for two previous views of one history reading
/// different values when never written; and for a history fallback clearing
/// to a value its texture does not take, or naming a selector the program
/// does not declare, a resource that is not its candidate, a selector that
/// does not choose among the previous view, a candidate that is itself a
/// previous view, or a selector an earlier history fallback, of another
/// history, names; and for a previous view falling back through a selector
/// that a pass names other than at the place that selector chooses for. A
/// retained program's transients share textures, as
/// [`hold_transients_no_two_passes_need_at_once_in_one_texture`] shares them.
pub(super) fn declared_frame_program_of(
    request: EscalateRequestDeclareFrameProgram,
) -> Result<FrameProgramDeclared> {
    let EscalateRequestDeclareFrameProgram {
        program,
        resources,
        passes,
        selectors,
        extent,
        frame_number,
        request_id: _,
    } = request;
    if let Some(program) = &program
        && let Some(frame_number) = frame_number
    {
        return Err(Error::GpuError(format!(
            "frame program `{program}` names frame {frame_number}; a retained program runs no \
             tick as it is declared, and each delta names its own frame"
        )));
    }
    if let Some(extent) = extent {
        refuse_an_extent_no_rule_follows(extent, &resources, &passes)?;
    }
    let mut resources = declared_resources_of_a_list(resources, extent)?;
    let histories = histories_named_by(&resources);
    let imports: Vec<(u32, ResourceKnownAtDeclaration)> = resources
        .iter()
        .zip(0u32..)
        .filter_map(|(resource, place)| match resource {
            ResourceDeclared::Imported(expected) => Some((place, expected.clone())),
            ResourceDeclared::SurfaceId(_)
            | ResourceDeclared::Export(..)
            | ResourceDeclared::Transient { .. }
            | ResourceDeclared::History(..) => None,
        })
        .collect();
    match &program {
        Some(_) => {
            refuse_a_program_past_what_a_delta_holds(&resources, &histories, &imports)?;
        }
        None => {
            if let Some((place, _)) = imports.first() {
                return Err(Error::GpuError(format!(
                    "resource {place} is an imported slot, and the declaration names no program; \
                     only a retained program's delta names the frame an imported slot reads"
                )));
            }
        }
    }
    let previous_views = previous_views_of(&mut resources);
    refuse_previous_views_of_one_history_reading_different_fallbacks(&previous_views)?;
    let mut passes = named_passes_of(passes, extent)?;
    let selectors = declared_selectors_of(selectors, &mut passes, resources.len())?;
    let mut history_fallbacks: Vec<TemporalHistoryFallback> = Vec::new();
    for previous_view in &previous_views {
        let Some(when_never_written) = &previous_view.when_never_written else {
            continue;
        };
        let fallback = declared_history_fallback(
            previous_view,
            when_never_written,
            &previous_views,
            &selectors,
            &history_fallbacks,
        )?;
        history_fallbacks.push(fallback);
    }
    refuse_a_previous_view_named_outside_its_selector(&mut passes, &selectors, &history_fallbacks)?;
    if program.is_some() {
        hold_transients_no_two_passes_need_at_once_in_one_texture(
            &mut resources,
            &passes,
            &selectors,
        );
    }
    Ok(FrameProgramDeclared {
        program,
        extent,
        resources,
        passes,
        selectors,
        history_fallbacks,
        histories: histories.into_iter().map(|(_, name)| name).collect(),
        imports,
    })
}

/// Each temporal history `resources` name, by name, in the order they first
/// name it, with the place of the resource that first names it.
fn histories_named_by(resources: &[ResourceDeclared]) -> Vec<(usize, String)> {
    let mut histories: Vec<(usize, String)> = Vec::new();
    for (place, resource) in resources.iter().enumerate() {
        if let ResourceDeclared::History(history, _) = resource
            && !histories.iter().any(|(_, named)| *named == history.name)
        {
            histories.push((place, history.name.clone()));
        }
    }
    histories
}

/// Refuse a retained program of `resources`, which name `histories` and
/// import `imports`, holding more temporal histories than a delta's reset
/// bits number, more imported slots than it names frames for, or more
/// exports than an answer carries frames for, naming the first past each.
/// A program holds any number of passes: a delta's enable bits number its
/// enable flags, which its passes share, and a pass naming a bit past them
/// is refused as it is named.
fn refuse_a_program_past_what_a_delta_holds(
    resources: &[ResourceDeclared],
    histories: &[(usize, String)],
    imports: &[(u32, ResourceKnownAtDeclaration)],
) -> Result<()> {
    if let Some((place, name)) = histories.get(FRAME_PROGRAM_DELTA_HISTORIES) {
        return Err(Error::GpuError(format!(
            "resource {place}, the temporal history `{name}`, is history {} of the program, past \
             the {FRAME_PROGRAM_DELTA_HISTORIES} a delta's reset bits number",
            FRAME_PROGRAM_DELTA_HISTORIES + 1
        )));
    }
    if let Some((place, _)) = imports.get(FRAME_PROGRAM_DELTA_IMPORTED_SLOTS) {
        return Err(Error::GpuError(format!(
            "resource {place}, imported slot {} of the program, is past the \
             {FRAME_PROGRAM_DELTA_IMPORTED_SLOTS} a delta names frames for",
            FRAME_PROGRAM_DELTA_IMPORTED_SLOTS + 1
        )));
    }
    let first_export_past = resources
        .iter()
        .enumerate()
        .filter_map(|(place, resource)| match resource {
            ResourceDeclared::Export(export, _) => Some((place, &export.output_pool_key)),
            ResourceDeclared::SurfaceId(_)
            | ResourceDeclared::Transient { .. }
            | ResourceDeclared::History(..)
            | ResourceDeclared::Imported(_) => None,
        })
        .nth(FRAME_PROGRAM_ANSWER_EXPORTED_FRAMES);
    if let Some((place, output_pool_key)) = first_export_past {
        return Err(Error::GpuError(format!(
            "resource {place}, the export through `{output_pool_key}`, is export {} of the \
             program, past the {FRAME_PROGRAM_ANSWER_EXPORTED_FRAMES} an answer carries frames for",
            FRAME_PROGRAM_ANSWER_EXPORTED_FRAMES + 1
        )));
    }
    Ok(())
}

/// Refuse `extent`, the declaration's, where it holds no pixel, and where no
/// texture of `resources` and no render area of `passes` follows it, so it
/// sizes nothing.
fn refuse_an_extent_no_rule_follows(
    extent: EscalateRequestExtent,
    resources: &[EscalateRequestFrameProgramResource],
    passes: &[EscalateRequestPass],
) -> Result<()> {
    let EscalateRequestExtent { width, height } = extent;
    if width == 0 || height == 0 {
        return Err(Error::GpuError(format!(
            "the declaration's extent {width}x{height} holds no pixel"
        )));
    }
    let a_texture_follows_it = resources.iter().any(|resource| {
        resource
            .shape_declared()
            .is_some_and(|shape| shape.extent_rule.follows_the_extent())
    });
    let a_render_area_follows_it = passes.iter().any(|pass| match pass {
        EscalateRequestPass::Draw(draw) => draw.render_area.follows_the_extent(),
        EscalateRequestPass::Dispatch(_)
        | EscalateRequestPass::Copy(_)
        | EscalateRequestPass::FillMipChain(_)
        | EscalateRequestPass::BuildMeshesAgain(_) => false,
    });
    if a_texture_follows_it || a_render_area_follows_it {
        return Ok(());
    }
    Err(Error::GpuError(format!(
        "the declaration's extent {width}x{height} sizes nothing: no texture's extent rule and \
         no draw's render area follows it"
    )))
}

/// Each previous view of a temporal history among `resources`, in their
/// order, what it reads when never written taken out of it.
fn previous_views_of(resources: &mut [ResourceDeclared]) -> Vec<PreviousViewOfTheWire> {
    resources
        .iter_mut()
        .zip(0u32..)
        .filter_map(|(resource, index)| match resource {
            ResourceDeclared::History(history, descriptor) => match &mut history.view {
                EscalateRequestHistoryView::Previous { when_never_written } => {
                    Some(PreviousViewOfTheWire {
                        resource: index,
                        history: history.name.clone(),
                        when_never_written: when_never_written.take(),
                        is_depth: descriptor.format.is_depth(),
                    })
                }
                EscalateRequestHistoryView::Current => None,
            },
            ResourceDeclared::SurfaceId(_)
            | ResourceDeclared::Export(..)
            | ResourceDeclared::Transient { .. }
            | ResourceDeclared::Imported(_) => None,
        })
        .collect()
}

/// Refuse two of `previous_views` of one temporal history that read
/// different values when never written, naming both: the views are one
/// texture, which reads one.
fn refuse_previous_views_of_one_history_reading_different_fallbacks(
    previous_views: &[PreviousViewOfTheWire],
) -> Result<()> {
    for (later, view) in previous_views.iter().enumerate() {
        if let Some(earlier) = previous_views[..later].iter().find(|earlier| {
            earlier.history == view.history && earlier.when_never_written != view.when_never_written
        }) {
            return Err(Error::GpuError(format!(
                "resources {} and {}, each the previous view of the temporal history `{}`, read \
                 different values when never written; the views are one texture, which reads one",
                earlier.resource, view.resource, view.history
            )));
        }
    }
    Ok(())
}

/// Each of `passes`, its name taken out of it and each draw's render area
/// come to the extent its rule comes to in a program of `extent`, and
/// refused, naming the pass, for an enable bit past
/// [`ENABLE_BITS_OF_A_FRAME_PROGRAM`], and for a draw whose render area
/// follows `extent` where the declaration carries none, or follows it and
/// names a viewport or a scissor.
fn named_passes_of(
    passes: Vec<EscalateRequestPass>,
    extent: Option<EscalateRequestExtent>,
) -> Result<Vec<PassDeclared>> {
    let pass_count = passes.len();
    let mut passes_of_each_kind: HashMap<&'static str, usize> = HashMap::new();
    passes
        .into_iter()
        .enumerate()
        .map(|(index, mut pass)| {
            let kind = pass.kind_named();
            let given_name = pass.take_given_name();
            let earlier_passes_of_its_kind = passes_of_each_kind.entry(kind).or_insert(0);
            let name = name_of_the_pass(given_name, kind, *earlier_passes_of_its_kind, pass_count);
            *earlier_passes_of_its_kind += 1;
            let the_pass = the_pass_called(index, &name);
            let enable_bit = pass.enable_bit();
            if let Some(bit) = enable_bit
                && bit >= ENABLE_BITS_OF_A_FRAME_PROGRAM
            {
                return Err(Error::GpuError(format!(
                    "{the_pass} names enable bit {bit}; a frame program's enable bits are below \
                     {ENABLE_BITS_OF_A_FRAME_PROGRAM}"
                )));
            }
            let pass = match pass {
                EscalateRequestPass::Draw(draw) => {
                    let render_area = extent_the_rule_comes_to(
                        draw.render_area,
                        extent,
                        format_args!("the render area of {the_pass}"),
                    )?;
                    if draw.render_area.follows_the_extent() {
                        for (named, is_named) in [
                            ("a viewport", draw.viewport.is_some()),
                            ("a scissor", draw.scissor.is_some()),
                        ] {
                            if is_named {
                                return Err(Error::GpuError(format!(
                                    "{the_pass} names {named}, and its render area follows the \
                                     program's extent; such a draw renders over the whole of \
                                     its render area"
                                )));
                            }
                        }
                    }
                    PassKindDeclared::Draw { draw, render_area }
                }
                EscalateRequestPass::Dispatch(dispatch) => PassKindDeclared::Dispatch(dispatch),
                EscalateRequestPass::Copy(copy) => PassKindDeclared::Copy(copy),
                EscalateRequestPass::FillMipChain(fill) => PassKindDeclared::FillMipChain(fill),
                EscalateRequestPass::BuildMeshesAgain(build) => {
                    PassKindDeclared::BuildMeshesAgain(build)
                }
            };
            Ok(PassDeclared {
                name,
                enable_bit,
                pass,
            })
        })
        .collect()
}

/// Each of `selectors` declared over `passes` and a program of
/// `resources_in_the_program` resources, the binding or target each chooses
/// for set to read its first candidate.
fn declared_selectors_of(
    selectors: Vec<EscalateRequestFrameProgramSelector>,
    passes: &mut [PassDeclared],
    resources_in_the_program: usize,
) -> Result<Vec<SelectorDeclared>> {
    let mut declared: Vec<SelectorDeclared> = Vec::with_capacity(selectors.len());
    for (index, selector) in selectors.into_iter().enumerate() {
        let EscalateRequestFrameProgramSelector {
            name,
            pass,
            chooses,
            candidates,
        } = selector;
        if name.is_empty() {
            return Err(Error::GpuError(format!(
                "selector {index} has no name; each selector of a program is named"
            )));
        }
        let refused = |refusal: String| Error::GpuError(format!("selector `{name}` {refusal}"));
        if declared.iter().any(|earlier| earlier.name == name) {
            return Err(refused(
                "is declared twice; each selector of a program has its own name".to_string(),
            ));
        }
        let pass_count = passes.len();
        let pass_index = usize::try_from(pass)
            .ok()
            .filter(|pass_index| *pass_index < pass_count)
            .ok_or_else(|| {
                refused(format!(
                    "chooses for pass {pass}, and the program holds {pass_count} pass(es)"
                ))
            })?;
        let Some((&first_candidate, later_candidates)) = candidates.split_first() else {
            return Err(refused("names no candidate".to_string()));
        };
        if let Some(outside) = candidates
            .iter()
            .find(|candidate| **candidate as usize >= resources_in_the_program)
        {
            return Err(refused(format!(
                "names resource {outside} as a candidate, which is not in the program's \
                 resources, which hold {resources_in_the_program}"
            )));
        }
        if let Some(earlier) = declared
            .iter()
            .find(|earlier| earlier.pass == pass_index && earlier.chooses == chooses)
        {
            return Err(refused(format!(
                "chooses for {} of {}, which selector `{}` chooses for",
                what_it_chooses(&chooses),
                the_pass_called(pass_index, &passes[pass_index].name),
                earlier.name
            )));
        }
        let declared_pass = &mut passes[pass_index];
        let the_pass = the_pass_called(pass_index, &declared_pass.name);
        let chosen = declared_pass
            .pass
            .place_a_selector_chooses(&chooses)
            .ok_or_else(|| {
                refused(format!(
                    "chooses for {} of {the_pass}, which it does not hold",
                    what_it_chooses(&chooses)
                ))
            })?;
        *chosen = first_candidate;
        let later_candidates = later_candidates.to_vec();
        declared.push(SelectorDeclared {
            name,
            pass: pass_index,
            chooses,
            first_candidate,
            later_candidates,
        });
    }
    Ok(declared)
}

/// How a refusal names the binding or target `chooses` names.
fn what_it_chooses(chooses: &EscalateRequestSelectorChooses) -> String {
    match chooses {
        EscalateRequestSelectorChooses::Binding(binding) if binding.element == 0 => {
            format!("binding `{}`", binding.name)
        }
        EscalateRequestSelectorChooses::Binding(binding) => {
            format!("element {} of binding `{}`", binding.element, binding.name)
        }
        EscalateRequestSelectorChooses::ColorTarget(index) => format!("color target {index}"),
        EscalateRequestSelectorChooses::DepthTarget => "the depth target".to_string(),
    }
}

/// What `previous_view` reads when never written, `when_never_written`,
/// declared against the program's `previous_views` and `selectors`, after
/// the history fallbacks `declared_before_it`.
fn declared_history_fallback(
    previous_view: &PreviousViewOfTheWire,
    when_never_written: &EscalateRequestHistoryWhenNeverWritten,
    previous_views: &[PreviousViewOfTheWire],
    selectors: &[SelectorDeclared],
    declared_before_it: &[TemporalHistoryFallback],
) -> Result<TemporalHistoryFallback> {
    let PreviousViewOfTheWire {
        resource,
        ref history,
        is_depth,
        ..
    } = *previous_view;
    let refused = |refusal: String| {
        Error::GpuError(format!(
            "resource {resource}, the previous view of the temporal history `{history}`, \
             {refusal}"
        ))
    };
    let when_never_written = match when_never_written {
        EscalateRequestHistoryWhenNeverWritten::Clear(values) => {
            let clear_value = clear_value_of_the_wire(values, is_depth)
                .map_err(|wrong_count| refused(format!("when never written, {wrong_count}")))?;
            WhenNeverWritten::Clear(clear_value)
        }
        EscalateRequestHistoryWhenNeverWritten::SelectorCandidate(candidate) => {
            let (selector_index, selector) = selectors
                .iter()
                .enumerate()
                .find(|(_, selector)| selector.name == candidate.selector)
                .ok_or_else(|| {
                    refused(format!(
                        "falls back to a candidate of selector `{}`, which the program does not \
                         declare",
                        candidate.selector
                    ))
                })?;
            if !selector.chooses_among(resource) {
                return Err(refused(format!(
                    "falls back to a candidate of selector `{}`, which does not choose among it; \
                     its candidates are {:?}",
                    selector.name,
                    selector.candidates()
                )));
            }
            if candidate.resource == resource || !selector.chooses_among(candidate.resource) {
                return Err(refused(format!(
                    "falls back to resource {}, which is not another candidate of selector `{}`; \
                     its candidates are {:?}",
                    candidate.resource,
                    selector.name,
                    selector.candidates()
                )));
            }
            if let Some(candidate_view) = previous_views
                .iter()
                .find(|view| view.resource == candidate.resource)
            {
                return Err(refused(format!(
                    "falls back to resource {}, the previous view of the temporal history `{}`, \
                     which no frame may have written either; a fallback reads a texture that \
                     holds what was written",
                    candidate_view.resource, candidate_view.history
                )));
            }
            if let Some(earlier) = declared_before_it.iter().find(|earlier| {
                earlier.history != *history
                    && matches!(
                        earlier.when_never_written,
                        WhenNeverWritten::SelectorCandidate { selector, .. }
                            if selector == selector_index
                    )
            }) {
                return Err(refused(format!(
                    "falls back through selector `{}`, which resource {}, the previous view of \
                     the temporal history `{}`, falls back through; a selector reads one \
                     history's fallback",
                    selector.name, earlier.resource, earlier.history
                )));
            }
            WhenNeverWritten::SelectorCandidate {
                selector: selector_index,
                resource: candidate.resource,
            }
        }
    };
    Ok(TemporalHistoryFallback {
        resource,
        history: history.clone(),
        when_never_written,
    })
}

/// Refuse a previous view of `history_fallbacks` falling back through a
/// selector of `selectors` that any of `passes` names other than at the
/// place that selector chooses for, naming the pass and the resource: there
/// the view is read whether or not a frame has written it.
fn refuse_a_previous_view_named_outside_its_selector(
    passes: &mut [PassDeclared],
    selectors: &[SelectorDeclared],
    history_fallbacks: &[TemporalHistoryFallback],
) -> Result<()> {
    for fallback in history_fallbacks {
        let WhenNeverWritten::SelectorCandidate { selector, .. } = fallback.when_never_written
        else {
            continue;
        };
        // Each fallback's selector was found among the program's selectors.
        let selector = &selectors[selector];
        for (index, declared_pass) in passes.iter_mut().enumerate() {
            let places_naming_it = declared_pass
                .pass
                .places_in_the_list_named()
                .into_iter()
                .filter(|place| *place == fallback.resource)
                .count();
            let through_its_selector = index == selector.pass
                && declared_pass
                    .pass
                    .place_a_selector_chooses(&selector.chooses)
                    .is_some_and(|place| *place == fallback.resource);
            if places_naming_it > usize::from(through_its_selector) {
                return Err(Error::GpuError(format!(
                    "{} names resource {}, the previous view of the temporal history `{}`, \
                     other than through selector `{}`, which it falls back through when never \
                     written; there it reads a texture no frame may have written",
                    the_pass_called(index, &declared_pass.name),
                    fallback.resource,
                    fallback.history,
                    selector.name
                )));
            }
        }
    }
    Ok(())
}
