// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list resolved once: everything about it that holds from one tick to
//! the next decided, and what one tick hands it in place of the values it was
//! resolved with.

use super::super::compute::{DispatchResolvedOnce, resolve_one_dispatch};
use super::super::graphics::{GraphicsDrawResolvedOnce, resolve_one_graphics_draw};
use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::frame_program_declared::{
    FrameProgramDeclared, PassDeclared, PassKindDeclared, SelectorDeclared,
    TemporalHistoryFallback, declared_frame_program_of,
};
use super::resources_of_a_list::ResourceDeclared;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestDrawPassDraw, EscalateRequestSelectorChooses,
};
use crate::core::context::GpuContextLimitedAccess;
use crate::core::error::{Error, Result};
use crate::core::rhi::{ScissorRect, Viewport};
use crate::iceoryx2::FrameProgramDrawCounts;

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
}

impl FrameProgramResolved {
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
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "a one-shot runs every pass with the values it was declared with, so only the \
                  tests read a pass's enable bit and per-frame slots"
    )
)]
pub(in super::super) struct PassResolvedOnce {
    pub(in super::super) name: String,
    pub(super) resolved: PassKindResolvedOnce,
    pub(in super::super) enable_bit: Option<u32>,
    pub(in super::super) slots: PerFrameSlotsOfOnePass,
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

/// Refuse a per-frame slot naming the push constants, where `push_constants`,
/// of the kernel `kernel_id`, whose push constants are `push_constant_size`
/// bytes, where it declares none.
pub(in super::super) fn refuse_a_push_constants_slot_on_a_kernel_declaring_none(
    push_constants: bool,
    push_constant_size: u32,
    kernel_id: &str,
) -> Result<()> {
    if push_constants && push_constant_size == 0 {
        return Err(Error::GpuError(format!(
            "a per-frame slot names the push constants of kernel {kernel_id:?}, which declares \
             none"
        )));
    }
    Ok(())
}

/// Which values of one draw a frame program takes per frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in super::super) struct PerFrameSlotsOfOneDraw {
    pub(in super::super) push_constants: bool,
    /// Each uniform buffer, by the binding the shaders declare it at.
    pub(in super::super) uniform_buffer_bindings: Vec<u32>,
    pub(in super::super) draw_counts: bool,
}

/// Which values of one dispatch a frame program takes per frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in super::super) struct PerFrameSlotsOfOneDispatch {
    pub(in super::super) push_constants: bool,
    pub(in super::super) group_count: bool,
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

/// What one tick of a resolved list hands it: the frame the tick is counted
/// in, and for any pass, by its place in the list, the values it runs with in
/// place of those it was resolved with, borrowed from where the tick reads
/// them.
#[derive(Debug, Clone, Default)]
pub(in super::super) struct FrameProgramTick<'values> {
    /// The call of the node's per-frame function the tick runs in, counted
    /// against the project's budget of frames in flight; `None` for a tick
    /// outside a frame, which is not counted.
    pub(in super::super) frame_number: Option<u64>,
    /// The values of each pass by its place; a pass past them, or `None`,
    /// runs with those it was resolved with.
    pub(in super::super) values_by_pass: Vec<Option<PassValuesForOneTick<'values>>>,
}

impl FrameProgramTick<'_> {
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
/// the binding the shaders declare it at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct UniformBufferBytesForOneTick<'values> {
    pub(in super::super) binding: u32,
    pub(in super::super) bytes: &'values [u8],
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
/// kernel does not declare. The helper's geometry buffers are held, when the
/// list draws, from its first draw's check through its last, and each draw
/// notes the refill generation it was checked under.
pub(in super::super) fn resolve_a_frame_program(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request: EscalateRequestDeclareFrameProgram,
) -> Result<FrameProgramResolved> {
    let FrameProgramDeclared {
        resources,
        passes,
        selectors,
        history_fallbacks,
    } = declared_frame_program_of(request)?;
    let host_gpu_context = sandbox.host_inner();
    // Each place a pass names is in the list, checked before the pass is
    // resolved.
    let surface_id_the_helper_names = |resource: u32| -> Result<&str> {
        resources[resource as usize]
            .surface_id_the_helper_names()
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "resource {resource} is a texture the engine holds for the list, which is \
                     not a geometry buffer this helper holds"
                ))
            })
    };
    let mut geometry_buffers = None;
    let mut resolved_passes = Vec::with_capacity(passes.len());
    for PassDeclared {
        name,
        enable_bit,
        pass,
    } in passes
    {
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
                    let draw = resolve_one_graphics_draw(
                        host_gpu_context,
                        registry,
                        geometry_buffers
                            .get_or_insert_with(|| registry.hold_the_geometry_buffers()),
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
                    let dispatch = resolve_one_dispatch(host_gpu_context, dispatch)?;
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
        resolved_passes.push(PassResolvedOnce {
            name,
            resolved,
            enable_bit,
            slots,
        });
    }
    Ok(FrameProgramResolved {
        resources,
        passes: resolved_passes,
        selectors,
        history_fallbacks,
    })
}
