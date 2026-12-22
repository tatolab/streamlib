// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list resolved once: everything about it that holds from one tick to
//! the next decided, and what one tick hands it in place of the values it was
//! resolved with.

use std::sync::Arc;

use super::super::compute::{DispatchResolvedOnce, resolve_one_dispatch};
use super::super::graphics::{
    GraphicsDrawResolvedOnce, resolve_one_graphics_draw, what_a_binding_of_the_kind_takes,
};
use super::super::handle_lifecycle::{ComputeKernelHold, EscalateHandleRegistry};
use super::super::surface_bound_kernel_binding::KernelBindingPlannedOverTheListsResources;
use super::frame_program_declared::{
    FrameProgramDeclared, PassDeclared, PassKindDeclared, SelectorDeclared,
    TemporalHistoryFallback, declared_frame_program_of, extent_the_rule_comes_to,
};
use super::frame_program_delta_layout::{
    PassTakingValues, PerFrameValueOfAPass, PerFrameValueToLayOut,
};
use super::imported_versions_leased::ImportedVersionLease;
use super::resources_of_a_list::{ResourceDeclared, ResourceKnownAtDeclaration};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestDrawPassDraw, EscalateRequestExtent,
    EscalateRequestExtentRule, EscalateRequestSelectorChooses, PerFrameValueNumber,
};
use crate::core::context::gpu_context::render_graph_compile::RenderGraphCompilesKept;
use crate::core::context::{GpuContextLimitedAccess, OneOffRegistration};
use crate::core::error::{Error, Result};
use crate::core::rhi::{ScissorRect, TextureFormat, TextureUsages, Viewport};
use crate::iceoryx2::{FrameProgramDrawCounts, FrameProgramPassEnableBits};

/// A pass list resolved once, which each tick runs: every resource declared
/// and its descriptor parsed, and every pass's kernel looked up, its bindings
/// planned over the list's resources, its geometry checked, its targets'
/// load and store ops read, its push constants and uniform buffers decoded
/// and the values it takes per frame checked against its kernel. Every place
/// in the list's resources a pass names is checked to be in the list once,
/// here. What changes from one tick to the next, the frame each export is
/// handed, the textures each transient and history view names and the
/// surface each resource resolves to, is resolved by the tick.
pub(in super::super) struct FrameProgramResolved {
    /// The name a retained program is kept under; `None` for a one-shot.
    pub(super) program: Option<String>,
    /// The extent each texture and render area following it comes to.
    pub(super) extent: Option<EscalateRequestExtent>,
    /// Each resource of the list, by its place in the list.
    pub(super) resources: Vec<ResourceDeclared>,
    /// Each pass of the list, in its order.
    pub(in super::super) passes: Vec<PassResolvedOnce>,
    /// Each selector of the program, in its order, which each tick sets the
    /// binding or target it chooses for to read the candidate it chooses.
    pub(in super::super) selectors: Vec<SelectorDeclared>,
    /// What each temporal history's previous view reads in a tick no tick
    /// before has written it, where the program names it.
    pub(in super::super) history_fallbacks: Vec<TemporalHistoryFallback>,
    /// Each temporal history the program names, in the order a delta's reset
    /// bits number them.
    pub(super) histories: Vec<String>,
    /// The place in the program's resources of each previous view of a
    /// temporal history, with the reset bit of its history.
    pub(super) previous_views_by_reset_bit: Vec<(usize, u32)>,
    /// The place in the program's resources of each imported slot and what
    /// every frame it reads is checked to be, in the order a delta names
    /// their frames in.
    pub(super) imports: Vec<(u32, ResourceKnownAtDeclaration)>,
    /// What the program was resolved against that the helper may release:
    /// each compute kernel a pass runs and each surface it names, as held
    /// when it was resolved.
    pub(super) resolved_against: Vec<RegistrationResolvedAgainst>,
    /// The render graph compiles its ticks share; `None` for a one-shot.
    pub(super) compiles_kept: Option<RenderGraphCompilesKept>,
}

/// One registration a program was resolved against, by the hold it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RegistrationResolvedAgainst {
    /// The compute kernel the pass at `pass` runs.
    ComputeKernel {
        pass: usize,
        kernel_id: String,
        hold: ComputeKernelHold,
    },
    /// The one-off the helper holds under the surface id the resource at
    /// `resource` names.
    OneOff {
        resource: u32,
        surface_id: String,
        registration: OneOffRegistration,
    },
}

/// A registration a program was resolved against that the helper has
/// released since, or released and registered again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RegistrationReleased {
    ComputeKernel { pass: usize, kernel_id: String },
    OneOff { resource: u32, surface_id: String },
}

impl FrameProgramResolved {
    /// The first registration the program was resolved against that
    /// `registry`'s helper no longer holds as it held it then; `None` where
    /// it holds each as it did.
    pub(super) fn a_registration_released_since(
        &self,
        registry: &EscalateHandleRegistry,
    ) -> Option<RegistrationReleased> {
        self.resolved_against
            .iter()
            .find_map(|resolved_against| match resolved_against {
                RegistrationResolvedAgainst::ComputeKernel {
                    pass,
                    kernel_id,
                    hold,
                } => (registry.compute_kernel_hold_of(kernel_id) != Some(*hold)).then(|| {
                    RegistrationReleased::ComputeKernel {
                        pass: *pass,
                        kernel_id: kernel_id.clone(),
                    }
                }),
                RegistrationResolvedAgainst::OneOff {
                    resource,
                    surface_id,
                    registration,
                } => (registry.one_off_registration_held_under(surface_id) != Some(*registration))
                    .then(|| RegistrationReleased::OneOff {
                        resource: *resource,
                        surface_id: surface_id.clone(),
                    }),
            })
    }

    /// Run each pass whose kernel the helper has registered since the program
    /// was resolved through the helper's own kernel from now on. A compute
    /// kernel so registered is then one the program was resolved against.
    pub(super) fn run_through_the_kernels_the_helper_registered_since(
        &mut self,
        registry: &EscalateHandleRegistry,
    ) {
        for (place, pass) in self.passes.iter_mut().enumerate() {
            match &mut pass.resolved {
                PassKindResolvedOnce::Draw(draw) => {
                    draw.draw_through_the_helpers_own_kernel_once_registered(registry);
                }
                PassKindResolvedOnce::Dispatch(dispatch) => {
                    if let Some(hold) =
                        dispatch.dispatch_through_the_helpers_own_kernel_once_registered(registry)
                    {
                        self.resolved_against
                            .push(RegistrationResolvedAgainst::ComputeKernel {
                                pass: place,
                                kernel_id: dispatch.kernel_id().to_string(),
                                hold,
                            });
                    }
                }
                PassKindResolvedOnce::Copy { .. } | PassKindResolvedOnce::FillMipChain { .. } => {}
            }
        }
    }

    /// Whether any texture or render area of the program follows its
    /// extent.
    pub(super) fn follows_an_extent(&self) -> bool {
        self.resources
            .iter()
            .any(ResourceDeclared::follows_the_extent)
            || self.passes.iter().any(|pass| {
                pass.render_area_rule
                    .is_some_and(|rule| rule.follows_the_extent())
            })
    }

    /// Size each texture and render area following the program's extent to
    /// what its rule comes to in `extent`, which the program then follows;
    /// answers whether `extent` is another than the one it followed.
    /// Refused, with nothing resized, for an extent of no pixel and for one
    /// a rule comes to no pixel in.
    pub(super) fn follow_the_extent(&mut self, extent: EscalateRequestExtent) -> Result<bool> {
        if self.extent == Some(extent) {
            return Ok(false);
        }
        let SizesAtTheExtent {
            resources: resource_sizes,
            render_areas,
        } = self.sizes_at_the_extent(extent)?;
        for (resource, size) in self.resources.iter_mut().zip(resource_sizes) {
            if let Some(size) = size {
                resource.resize_to(size);
            }
        }
        for (pass, render_area) in self.passes.iter_mut().zip(render_areas) {
            if let (Some(render_area), PassKindResolvedOnce::Draw(draw)) =
                (render_area, &mut pass.resolved)
            {
                draw.extent = (render_area.width, render_area.height);
            }
        }
        self.extent = Some(extent);
        Ok(true)
    }

    /// Whether the program can follow `extent`, as
    /// [`Self::follow_the_extent`] refuses it, leaving the program as it is.
    pub(super) fn can_follow_the_extent(&self, extent: EscalateRequestExtent) -> bool {
        self.extent == Some(extent) || self.sizes_at_the_extent(extent).is_ok()
    }

    /// The size each resource and the render area of each pass come to at
    /// `extent`; refused as [`Self::follow_the_extent`] refuses it.
    fn sizes_at_the_extent(&self, extent: EscalateRequestExtent) -> Result<SizesAtTheExtent> {
        if extent.width == 0 || extent.height == 0 {
            return Err(Error::GpuError(format!(
                "the extent {}x{} holds no pixel",
                extent.width, extent.height
            )));
        }
        let resource_sizes = self
            .resources
            .iter()
            .map(|resource| resource.size_at_the_extent(extent))
            .collect::<Result<Vec<_>>>()?;
        let render_areas = self
            .passes
            .iter()
            .map(|pass| match pass.render_area_rule {
                Some(rule) if rule.follows_the_extent() => {
                    extent_the_rule_comes_to(rule, Some(extent), format_args!("a render area"))
                        .map(Some)
                }
                Some(_) | None => Ok(None),
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(SizesAtTheExtent {
            resources: resource_sizes,
            render_areas,
        })
    }

    /// The name of each texture the engine holds for the program under a
    /// name: each transient and temporal history it names, once.
    pub(super) fn names_the_engine_holds_textures_under(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for name in self.names_held_under() {
            if !names.iter().any(|named| named == name) {
                names.push(name.to_string());
            }
        }
        names
    }

    /// The name of each texture the engine holds for the program under a
    /// name, as each resource names it, a name two resources name twice.
    pub(super) fn names_held_under(&self) -> impl Iterator<Item = &str> {
        self.resources
            .iter()
            .filter_map(ResourceDeclared::name_held_under)
    }

    /// Each per-frame value of each pass, in the program's order, with its
    /// bytes, to lay out in a delta's arena.
    pub(super) fn per_frame_values_to_lay_out(&self) -> Vec<PerFrameValueToLayOut> {
        let mut values = Vec::new();
        for (index, pass) in self.passes.iter().enumerate() {
            let (taken_by, kinds_and_sizes) = match (&pass.resolved, &pass.slots) {
                (PassKindResolvedOnce::Draw(draw), PerFrameSlotsOfOnePass::Draw(slots)) => {
                    (PassTakingValues::Draw, draw.per_frame_values_of(slots))
                }
                (
                    PassKindResolvedOnce::Dispatch(dispatch),
                    PerFrameSlotsOfOnePass::Dispatch(slots),
                ) => (
                    PassTakingValues::Dispatch,
                    dispatch.per_frame_values_of(slots),
                ),
                _ => continue,
            };
            values.extend(kinds_and_sizes.into_iter().map(
                |PerFrameValueOfAPass {
                     per_frame_value_number,
                     kind,
                     size,
                 }| PerFrameValueToLayOut {
                    pass: index,
                    pass_name: pass.name.clone(),
                    taken_by,
                    per_frame_value_number,
                    kind,
                    size,
                },
            ));
        }
        values
    }

    /// Whether any pass of the list draws.
    pub(super) fn draws(&self) -> bool {
        self.passes
            .iter()
            .any(|pass| matches!(pass.resolved, PassKindResolvedOnce::Draw(_)))
    }
}

/// One pass of a list resolved once, the name it is refused under and
/// reports its GPU time by, and what a retained program reads of it: the
/// enable bit that runs it and the values it takes per frame.
pub(in super::super) struct PassResolvedOnce {
    pub(in super::super) name: String,
    pub(super) resolved: PassKindResolvedOnce,
    pub(in super::super) enable_bit: Option<u32>,
    pub(in super::super) slots: PerFrameSlotsOfOnePass,
    /// The extent rule of a draw's render area; `None` for any other pass.
    pub(super) render_area_rule: Option<EscalateRequestExtentRule>,
}

/// Which values of one pass a frame program takes per frame in place of
/// those it was declared with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum PerFrameSlotsOfOnePass {
    Draw(PerFrameSlotsOfOneDraw),
    Dispatch(PerFrameSlotsOfOneDispatch),
    /// A copy or a mip-chain fill, which takes none.
    TakesNoPerFrameValue,
}

/// Refuse a per-frame slot naming the push constants, where `push_constants`
/// names the value they read, of the kernel `kernel_id`, whose push
/// constants are `push_constant_size` bytes, where it declares none.
pub(in super::super) fn refuse_a_push_constants_slot_on_a_kernel_declaring_none(
    push_constants: Option<PerFrameValueNumber>,
    push_constant_size: u32,
    kernel_id: &str,
) -> Result<()> {
    if push_constants.is_some() && push_constant_size == 0 {
        return Err(Error::GpuError(format!(
            "a per-frame slot names the push constants of kernel {kernel_id:?}, which declares \
             none"
        )));
    }
    Ok(())
}

/// Which values of one draw a frame program takes per frame, each by the
/// number of the per-frame value it reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in super::super) struct PerFrameSlotsOfOneDraw {
    pub(in super::super) push_constants: Option<PerFrameValueNumber>,
    /// Each uniform buffer, by the binding the shaders declare it at, and
    /// the number of the value it reads.
    pub(in super::super) uniform_buffers: Vec<PerFrameUniformBufferOfOneDraw>,
    pub(in super::super) draw_counts: Option<PerFrameValueNumber>,
    pub(in super::super) viewport_scissor: Option<PerFrameValueNumber>,
}

/// One uniform buffer of a draw a frame program takes per frame: the
/// binding the shaders declare it at, the number of the value it reads, and
/// where that value is written into its declared bytes, or `None` where it
/// is the whole buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct PerFrameUniformBufferOfOneDraw {
    pub(in super::super) binding: u32,
    pub(in super::super) per_frame_value_number: PerFrameValueNumber,
    pub(in super::super) patched_at_offsets: Option<UniformBufferPatchedAt>,
}

/// Where a per-frame value of `bytes` bytes is written into a uniform
/// buffer's declared bytes each frame: at each of `offsets`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct UniformBufferPatchedAt {
    pub(in super::super) offsets: Arc<[u32]>,
    pub(in super::super) bytes: u32,
}

/// Which values of one dispatch a frame program takes per frame, each by
/// the number of the per-frame value it reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in super::super) struct PerFrameSlotsOfOneDispatch {
    pub(in super::super) push_constants: Option<PerFrameValueNumber>,
    pub(in super::super) group_count: Option<PerFrameValueNumber>,
}

/// What one pass of a list resolves to once, by its kind.
pub(super) enum PassKindResolvedOnce {
    /// Boxed: a draw carries far more than any other pass.
    Draw(Box<GraphicsDrawResolvedOnce>),
    Dispatch(DispatchResolvedOnce),
    /// A copy between two resources, each by its place in the list.
    Copy {
        source: u32,
        destination: u32,
    },
    /// A fill of the mip chain of a resource, by its place in the list.
    FillMipChain {
        resource: u32,
    },
}

impl PassKindResolvedOnce {
    /// The place in the list's resources the binding or target `chooses`
    /// names reads; `None` where the pass holds none such.
    pub(super) fn place_a_selector_chooses(
        &mut self,
        chooses: &EscalateRequestSelectorChooses,
    ) -> Option<&mut u32> {
        match self {
            Self::Draw(draw) => draw.place_a_selector_chooses(chooses),
            Self::Dispatch(dispatch) => dispatch.place_a_selector_chooses(chooses),
            Self::Copy { .. } | Self::FillMipChain { .. } => None,
        }
    }

    /// Each binding of the pass, planned over the list's resources; none for
    /// a copy and a mip-chain fill, which bind none.
    fn bindings_planned(&self) -> &[KernelBindingPlannedOverTheListsResources] {
        match self {
            Self::Draw(draw) => draw.bindings_planned(),
            Self::Dispatch(dispatch) => dispatch.bindings_planned(),
            Self::Copy { .. } | Self::FillMipChain { .. } => &[],
        }
    }

    /// The kind of pass this is, as the wire names it.
    pub(super) fn kind_named(&self) -> &'static str {
        match self {
            Self::Draw(_) => "draw",
            Self::Dispatch(_) => "dispatch",
            Self::Copy { .. } => "copy",
            Self::FillMipChain { .. } => "fill_mip_chain",
        }
    }
}

/// The size each resource of a program and the render area of each of its
/// passes come to at one extent, by place; `None` for one following no
/// extent.
struct SizesAtTheExtent {
    resources: Vec<Option<EscalateRequestExtent>>,
    render_areas: Vec<Option<EscalateRequestExtent>>,
}

/// What one tick of a resolved list hands it: the frame the tick is counted
/// in, and for any pass, by its place in the list, the values it runs with in
/// place of those it was resolved with, borrowed from where the tick reads
/// them.
#[derive(Default)]
pub(in super::super) struct FrameProgramTick<'values> {
    /// The call of the node's per-frame function the tick runs in, counted
    /// against the project's budget of frames in flight; `None` for a tick
    /// outside a frame, which is not counted.
    pub(in super::super) frame_number: Option<u64>,
    /// The values of each pass by its place; a pass past them, or `None`,
    /// runs with those it was resolved with.
    pub(in super::super) values_by_pass: Vec<Option<PassValuesForOneTick<'values>>>,
    /// The enable bits that run their passes; `None` runs every pass. A pass
    /// naming no enable bit always runs.
    pub(in super::super) enable_bits: Option<FrameProgramPassEnableBits>,
    /// The candidate each selector chooses, by its index among the
    /// selector's candidates, in the program's order; empty chooses each
    /// one's first.
    pub(in super::super) choices: &'values [u8],
    /// The reset bits of the temporal histories whose previous view reads
    /// its fallback this tick, as one no tick has written does: bit `n`
    /// resets the program's history `n`.
    pub(in super::super) histories_reset: u64,
    /// The surface id of the frame each imported slot reads this tick, by
    /// the place of its resource in the program.
    pub(in super::super) imported_surface_ids: Vec<(u32, String)>,
    /// The lease on the version of each imported frame the tick reads, held
    /// against its producer's reuse until the tick's submission completes.
    pub(in super::super) imported_frames_claimed: Vec<ImportedVersionLease>,
    /// The extent the tick follows, which the program follows back where
    /// the tick is not submitted; `None` for a program following none.
    pub(in super::super) extent_to_follow: Option<EscalateRequestExtent>,
}

impl FrameProgramTick<'_> {
    /// Whether a pass naming `enable_bit` runs this tick.
    pub(super) fn runs(&self, enable_bit: Option<u32>) -> bool {
        match (self.enable_bits, enable_bit) {
            (Some(bits), Some(bit)) => bits.enables(bit),
            (None, _) | (_, None) => true,
        }
    }

    /// The values this tick hands the pass at `pass`; `None` where it hands
    /// it none.
    pub(super) fn values_of_the_pass(&self, pass: usize) -> Option<&PassValuesForOneTick<'_>> {
        self.values_by_pass.get(pass).and_then(Option::as_ref)
    }
}

/// The values one pass runs with for one tick in place of those it was
/// resolved with, by the kind of pass that takes them; a copy and a mip-chain
/// fill take none.
#[derive(Debug, Clone)]
pub(in super::super) enum PassValuesForOneTick<'values> {
    Draw(DrawValuesForOneTick<'values>),
    Dispatch(DispatchValuesForOneTick<'values>),
}

impl<'values> PassValuesForOneTick<'values> {
    /// The kind of pass that takes these values, as the wire names it.
    pub(super) fn kind_named(&self) -> &'static str {
        match self {
            Self::Draw(_) => "draw",
            Self::Dispatch(_) => "dispatch",
        }
    }

    /// The values of a draw, `None` for those of any other pass.
    pub(super) fn of_a_draw(&self) -> Option<&DrawValuesForOneTick<'values>> {
        match self {
            Self::Draw(values) => Some(values),
            Self::Dispatch(_) => None,
        }
    }

    /// The values of a dispatch, `None` for those of any other pass.
    pub(super) fn of_a_dispatch(&self) -> Option<&DispatchValuesForOneTick<'values>> {
        match self {
            Self::Dispatch(values) => Some(values),
            Self::Draw(_) => None,
        }
    }
}

/// The values one draw runs with for one tick; each left out keeps the
/// resolved one.
#[derive(Debug, Clone, Default)]
pub(in super::super) struct DrawValuesForOneTick<'values> {
    /// The push-constant bytes.
    pub(in super::super) push_constants: Option<&'values [u8]>,
    /// The bytes of uniform buffers, each by its binding.
    pub(in super::super) uniform_buffers: Vec<UniformBufferBytesForOneTick<'values>>,
    /// The counts the draw reads by, which its geometry is checked against.
    pub(in super::super) draw_counts: Option<DrawCountsForOneTick>,
    /// The viewport and scissor of a draw that names both.
    pub(in super::super) viewport_and_scissor: Option<(Viewport, ScissorRect)>,
}

/// The bytes one uniform buffer of a draw is filled with for one tick, by
/// the binding the shaders declare it at: the whole buffer where
/// `patched_at_offsets` is `None`, or written over the bytes it was declared
/// with at each offset it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct UniformBufferBytesForOneTick<'values> {
    pub(in super::super) binding: u32,
    pub(in super::super) bytes: &'values [u8],
    pub(in super::super) patched_at_offsets: Option<Arc<[u32]>>,
}

/// The values one dispatch runs with for one tick; each left out keeps the
/// resolved one.
#[derive(Debug, Clone, Default)]
pub(in super::super) struct DispatchValuesForOneTick<'values> {
    /// The push-constant bytes.
    pub(in super::super) push_constants: Option<&'values [u8]>,
    /// The group counts.
    pub(in super::super) group_count: Option<[u32; 3]>,
}

/// The counts one draw reads its vertices, indices and instances by, as a
/// delta's arena carries them.
pub(in super::super) type DrawCountsForOneTick = FrameProgramDrawCounts;

impl From<&EscalateRequestDrawPassDraw> for DrawCountsForOneTick {
    fn from(draw: &EscalateRequestDrawPassDraw) -> Self {
        Self {
            vertex_count: draw.vertex_count,
            first_vertex: draw.first_vertex,
            index_count: draw.index_count,
            first_index: draw.first_index,
            vertex_offset: draw.vertex_offset,
            instance_count: draw.instance_count,
            first_instance: draw.first_instance,
        }
    }
}

/// Refuse `resource`, a place a pass names, unless it is in a list of
/// `resources_in_the_list` resources.
fn refuse_a_place_outside_the_list(resource: u32, resources_in_the_list: usize) -> Result<()> {
    if (resource as usize) < resources_in_the_list {
        Ok(())
    } else {
        Err(Error::GpuError(format!(
            "resource {resource} is not in the list's resources, which hold \
             {resources_in_the_list}"
        )))
    }
}

/// `refusal`, prefixed by `name` where it is not empty.
pub(super) fn refused_in(name: &str, refusal: Error) -> Error {
    if name.is_empty() {
        refusal
    } else {
        Error::GpuError(format!("{name}: {refusal}"))
    }
}

/// Resolve the frame program `request` declares once, everything about it
/// that holds from one tick to the next: the program declared and refused as
/// [`declared_frame_program_of`] refuses it, and each pass, in the list's
/// order, refused under its name for any place it names outside the list's
/// resources, a decode, an unknown kernel, a binding that does not match the
/// shaders, a draw's geometry out of bounds or its target's load op naming a
/// clear value it does not take, and a per-frame slot naming a value its
/// kernel does not declare, and a per-frame viewport and scissor on a draw
/// whose render area follows the extent or whose declared viewport and
/// scissor [`why_a_viewport_and_scissor_are_refused`] refuses; then each
/// candidate of each selector, refused as
/// [`refuse_a_candidate_its_place_does_not_take`] refuses it, and each
/// binding, refused as [`refuse_a_binding_naming_what_it_does_not_take`]
/// refuses it. The helper's
/// geometry buffers are held, when the list draws, from its first draw's
/// check through its last, and each draw notes the refill generation it was
/// checked under. Each compute kernel a pass runs and each surface the helper
/// holds that a resource names is noted with the hold it is.
pub(in super::super) fn resolve_a_frame_program(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request: EscalateRequestDeclareFrameProgram,
) -> Result<FrameProgramResolved> {
    let FrameProgramDeclared {
        program,
        extent,
        resources,
        passes,
        selectors,
        history_fallbacks,
        histories,
        imports,
    } = declared_frame_program_of(request)?;
    let host_gpu_context = sandbox.host_inner();
    // Each place a pass names is in the list, checked before the pass is
    // resolved.
    let surface_id_the_helper_names = |resource: u32| -> Result<&str> {
        resources
            .get(resource as usize)
            .and_then(ResourceDeclared::surface_id_the_helper_names)
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "resource {resource} is a texture the engine holds for the list, which is \
                     not a geometry buffer this helper holds"
                ))
            })
    };
    let mut geometry_buffers = None;
    let passes_declared = passes.len();
    let mut resolved_passes = Vec::with_capacity(passes_declared);
    let mut resolved_against = Vec::new();
    for PassDeclared {
        name,
        enable_bit,
        pass,
    } in passes
    {
        let render_area_rule = match &pass {
            PassKindDeclared::Draw { draw, .. } => Some(draw.render_area),
            PassKindDeclared::Dispatch(_)
            | PassKindDeclared::Copy(_)
            | PassKindDeclared::FillMipChain(_) => None,
        };
        let (resolved, slots) = pass
            .places_in_the_list_named()
            .into_iter()
            .try_for_each(|resource| refuse_a_place_outside_the_list(resource, resources.len()))
            .and_then(|()| match pass {
                PassKindDeclared::Draw {
                    mut draw,
                    render_area,
                } => {
                    let slots = std::mem::take(&mut draw.slots);
                    if slots.viewport_scissor.is_some()
                        && render_area_rule.is_some_and(|rule| rule.follows_the_extent())
                    {
                        return Err(Error::GpuError(
                            "a per-frame slot names the viewport and scissor of a draw whose \
                             render area follows the program's extent; only a draw whose render \
                             area is fixed names them"
                                .to_string(),
                        ));
                    }
                    let draw = resolve_one_graphics_draw(
                        host_gpu_context,
                        registry,
                        geometry_buffers.get_or_insert_with(|| registry.hold_the_helper_buffers()),
                        *draw,
                        render_area,
                        &surface_id_the_helper_names,
                    )?;
                    let slots = draw.per_frame_slots_of(slots)?;
                    Ok((
                        PassKindResolvedOnce::Draw(Box::new(draw)),
                        PerFrameSlotsOfOnePass::Draw(slots),
                    ))
                }
                PassKindDeclared::Dispatch(mut dispatch) => {
                    let slots = std::mem::take(&mut dispatch.slots);
                    let dispatch = resolve_one_dispatch(host_gpu_context, registry, dispatch)?;
                    let slots = dispatch.per_frame_slots_of(slots)?;
                    Ok((
                        PassKindResolvedOnce::Dispatch(dispatch),
                        PerFrameSlotsOfOnePass::Dispatch(slots),
                    ))
                }
                PassKindDeclared::Copy(copy) => Ok((
                    PassKindResolvedOnce::Copy {
                        source: copy.source,
                        destination: copy.destination,
                    },
                    PerFrameSlotsOfOnePass::TakesNoPerFrameValue,
                )),
                PassKindDeclared::FillMipChain(fill) => Ok((
                    PassKindResolvedOnce::FillMipChain {
                        resource: fill.resource,
                    },
                    PerFrameSlotsOfOnePass::TakesNoPerFrameValue,
                )),
            })
            .map_err(|refusal| refused_in(&name, refusal))?;
        if let PassKindResolvedOnce::Dispatch(dispatch) = &resolved
            && let Some(hold) = registry.compute_kernel_hold_of(dispatch.kernel_id())
        {
            resolved_against.push(RegistrationResolvedAgainst::ComputeKernel {
                pass: resolved_passes.len(),
                kernel_id: dispatch.kernel_id().to_string(),
                hold,
            });
        }
        resolved_passes.push(PassResolvedOnce {
            name,
            resolved,
            enable_bit,
            slots,
            render_area_rule,
        });
    }
    drop(geometry_buffers);
    for (resource, declared) in (0u32..).zip(&resources) {
        if let Some(surface_id) = declared.surface_id_the_helper_names()
            && let Some(registration) = registry.one_off_registration_held_under(surface_id)
        {
            resolved_against.push(RegistrationResolvedAgainst::OneOff {
                resource,
                surface_id: surface_id.to_string(),
                registration,
            });
        }
    }
    for selector in &selectors {
        let pass = resolved_passes.get_mut(selector.pass).ok_or_else(|| {
            Error::GpuError(format!(
                "selector `{}` chooses for pass {}, and the program holds {} pass(es)",
                selector.name, selector.pass, passes_declared
            ))
        })?;
        refuse_a_candidate_its_place_does_not_take(selector, pass, &resources)?;
    }
    for pass in &resolved_passes {
        refuse_a_binding_naming_what_it_does_not_take(pass, &resources)?;
    }
    let previous_views_by_reset_bit = previous_views_by_reset_bit(&resources, &histories);
    Ok(FrameProgramResolved {
        compiles_kept: program.is_some().then(RenderGraphCompilesKept::default),
        program,
        extent,
        resources,
        passes: resolved_passes,
        selectors,
        history_fallbacks,
        histories,
        previous_views_by_reset_bit,
        imports,
        resolved_against,
    })
}

/// The place of each previous view among `resources`, with the reset bit of
/// its history: its place among `histories`.
fn previous_views_by_reset_bit(
    resources: &[ResourceDeclared],
    histories: &[String],
) -> Vec<(usize, u32)> {
    resources
        .iter()
        .enumerate()
        .filter_map(|(place, resource)| {
            let history = resource.history_a_previous_view_reads()?;
            let reset_bit = histories.iter().position(|named| named == history)?;
            Some((place, u32::try_from(reset_bit).ok()?))
        })
        .collect()
}

/// Refuse a candidate of `selector`, which chooses for a binding or target
/// of `pass`, that is known as it is declared and is not what that binding
/// or target takes, naming the selector, the candidate and what it is not: a
/// texture created to be sampled for a sampled binding, to be stored to for
/// a storage image, a pixel buffer for a storage buffer, a texture of the
/// kernel's color format created to be drawn into for a color target, and
/// one of its depth format created to be a depth attachment for its depth
/// target.
fn refuse_a_candidate_its_place_does_not_take(
    selector: &SelectorDeclared,
    pass: &mut PassResolvedOnce,
    resources: &[ResourceDeclared],
) -> Result<()> {
    let takes = match &mut pass.resolved {
        PassKindResolvedOnce::Draw(draw) => draw.what_a_selector_s_place_takes(&selector.chooses),
        PassKindResolvedOnce::Dispatch(dispatch) => {
            dispatch.what_a_selector_s_place_takes(&selector.chooses)
        }
        PassKindResolvedOnce::Copy { .. } | PassKindResolvedOnce::FillMipChain { .. } => None,
    };
    let Some(takes) = takes else {
        return Ok(());
    };
    for candidate in selector.candidates() {
        // Each candidate was checked to be in the program as it was
        // declared; one that is not is known as nothing.
        let Some(known) = resources
            .get(candidate as usize)
            .and_then(ResourceDeclared::known_at_declaration)
        else {
            continue;
        };
        if let Some(why_not) =
            takes.why_it_does_not_take(&known, HowThePlaceNamesIt::AsASelectorsCandidate)
        {
            return Err(refused_in(
                &pass.name,
                Error::GpuError(format!(
                    "selector `{}` names resource {candidate} as a candidate, which {why_not}",
                    selector.name
                )),
            ));
        }
    }
    Ok(())
}

/// Refuse a binding of `pass` naming a resource among `resources` that is
/// known as it is declared and is not what the binding takes, as
/// [`WhatASelectorsPlaceTakes::why_it_does_not_take`] reads it, naming the
/// pass, the binding and the resource. A binding a selector chooses for
/// names its first candidate, which
/// [`refuse_a_candidate_its_place_does_not_take`] checked.
fn refuse_a_binding_naming_what_it_does_not_take(
    pass: &PassResolvedOnce,
    resources: &[ResourceDeclared],
) -> Result<()> {
    for binding in pass.resolved.bindings_planned() {
        // Each place a binding names was checked to be in the list as the
        // pass was resolved; one that is not is known as nothing.
        let Some(known) = resources
            .get(binding.target as usize)
            .and_then(ResourceDeclared::known_at_declaration)
        else {
            continue;
        };
        if let Some(why_not) = what_a_binding_of_the_kind_takes(binding.kind)
            .why_it_does_not_take(&known, HowThePlaceNamesIt::AsTheResourceItBinds)
        {
            let what = if binding.element == 0 {
                format!("binding `{}`", binding.name)
            } else {
                format!("element {} of binding `{}`", binding.element, binding.name)
            };
            return Err(refused_in(
                &pass.name,
                Error::GpuError(format!(
                    "{what} names resource {}, which {why_not}",
                    binding.target
                )),
            ));
        }
    }
    Ok(())
}

/// How the binding or target a resource is checked against names it: as a
/// candidate of the selector choosing for it, or as the resource it binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HowThePlaceNamesIt {
    AsASelectorsCandidate,
    AsTheResourceItBinds,
}

impl HowThePlaceNamesIt {
    /// How a refusal names the place from the resource it names.
    fn relative_clause(self) -> &'static str {
        match self {
            Self::AsASelectorsCandidate => "it chooses for",
            Self::AsTheResourceItBinds => "it is bound to",
        }
    }
}

/// What the binding or target a selector chooses for takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum WhatASelectorsPlaceTakes {
    SampledTexture,
    StorageImage,
    StorageBuffer,
    ColorTarget(TextureFormat),
    DepthTarget(Option<TextureFormat>),
}

impl WhatASelectorsPlaceTakes {
    /// Why this place does not take a resource `known` to be what it is,
    /// the place named from the resource as `how_named` names it; `None`
    /// where it takes it. A storage buffer binds only a tensor storage
    /// buffer the graph holds, which neither a texture nor a pixel buffer
    /// is, and every other place takes a texture.
    pub(super) fn why_it_does_not_take(
        self,
        known: &ResourceKnownAtDeclaration,
        how_named: HowThePlaceNamesIt,
    ) -> Option<String> {
        let relative_clause = how_named.relative_clause();
        let takes_a_storage_buffer = matches!(self, Self::StorageBuffer);
        let (format, usage) = match known {
            ResourceKnownAtDeclaration::Texture { format, usage } => (*format, *usage),
            ResourceKnownAtDeclaration::PixelBuffer { .. } if takes_a_storage_buffer => {
                return Some(format!(
                    "is a pixel buffer, and the storage buffer {relative_clause} binds only a \
                     tensor storage buffer the graph holds"
                ));
            }
            ResourceKnownAtDeclaration::StorageBuffer(_) if takes_a_storage_buffer => return None,
            ResourceKnownAtDeclaration::PixelBuffer { .. } => {
                return Some(self.taking_a_texture("a pixel buffer", relative_clause));
            }
            ResourceKnownAtDeclaration::StorageBuffer(layout) => {
                return Some(self.taking_a_texture(
                    &format!("a {} storage buffer", layout.element_type()),
                    relative_clause,
                ));
            }
        };
        let format_named = format.wire_name();
        match self {
            Self::SampledTexture if !usage.contains(TextureUsages::TEXTURE_BINDING) => {
                Some(format!(
                    "is a {format_named} texture not created to be sampled, which the sampled binding {relative_clause} samples"
                ))
            }
            Self::StorageImage if !usage.contains(TextureUsages::STORAGE_BINDING) => Some(format!(
                "is a {format_named} texture not created to be stored to, which the storage image {relative_clause} stores to"
            )),
            Self::StorageBuffer => Some(format!(
                "is a {format_named} texture, and the storage buffer {relative_clause} takes a buffer"
            )),
            Self::ColorTarget(target_format)
                if target_format != format || !usage.contains(TextureUsages::RENDER_ATTACHMENT) =>
            {
                Some(format!(
                    "is a {format_named} texture{}, and the color target {relative_clause} draws {}",
                    if usage.contains(TextureUsages::RENDER_ATTACHMENT) {
                        ""
                    } else {
                        " not created to be drawn into"
                    },
                    target_format.wire_name()
                ))
            }
            Self::DepthTarget(depth_format)
                if depth_format != Some(format)
                    || !usage.contains(TextureUsages::DEPTH_ATTACHMENT) =>
            {
                Some(format!(
                    "is a {format_named} texture{}, and the depth target {relative_clause} draws {}",
                    if usage.contains(TextureUsages::DEPTH_ATTACHMENT) {
                        ""
                    } else {
                        " not created to be drawn into as a depth attachment"
                    },
                    depth_format.map_or("no depth", |format| format.wire_name())
                ))
            }
            Self::SampledTexture
            | Self::StorageImage
            | Self::ColorTarget(_)
            | Self::DepthTarget(_) => None,
        }
    }

    /// Why this place, which takes a texture, does not take `what_it_is`, as
    /// `relative_clause` names the place from it.
    fn taking_a_texture(self, what_it_is: &str, relative_clause: &str) -> String {
        format!(
            "is {what_it_is}, and the {} {relative_clause} takes a texture",
            self.named()
        )
    }

    /// How a refusal names this place.
    fn named(self) -> &'static str {
        match self {
            Self::SampledTexture => "sampled binding",
            Self::StorageImage => "storage image",
            Self::StorageBuffer => "storage buffer",
            Self::ColorTarget(_) => "color target",
            Self::DepthTarget(_) => "depth target",
        }
    }
}
