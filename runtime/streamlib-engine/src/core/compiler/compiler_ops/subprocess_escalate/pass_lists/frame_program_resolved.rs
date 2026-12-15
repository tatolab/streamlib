// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list resolved once: everything about it that holds from one tick to
//! the next decided, and what one tick hands it in place of the values it was
//! resolved with.

use std::collections::HashMap;

use super::super::compute::{DispatchResolvedOnce, resolve_one_dispatch};
use super::super::graphics::{GraphicsDrawResolvedOnce, resolve_one_graphics_draw};
use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::resources_of_a_list::{ResourceDeclared, declared_resources_of_a_list};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDrawPassDraw, EscalateRequestPass, EscalateRequestRunPasses,
};
use crate::core::context::GpuContextLimitedAccess;
use crate::core::context::pass_declaration::UniformBufferFill;
use crate::core::error::{Error, Result};

/// A pass list resolved once, which each tick runs: every resource declared
/// and its descriptor parsed, and every pass's kernel looked up, its bindings
/// planned over the list's resources, its geometry checked, its targets'
/// load and store ops read and its push constants and uniform buffers
/// decoded. Every place in the list's resources a pass names is checked to be
/// in the list once, here. What changes from one tick to the next, the frame
/// each export is handed, the textures each transient and history view names
/// and the surface each resource resolves to, is resolved by the tick.
pub(in super::super) struct FrameProgramResolved {
    /// Each resource of the list, by its place in the list.
    pub(super) resources: Vec<ResourceDeclared>,
    /// Each pass of the list, in its order.
    pub(super) passes: Vec<PassResolvedOnce>,
}

impl FrameProgramResolved {
    /// Whether any pass of the list draws.
    pub(super) fn draws(&self) -> bool {
        self.passes
            .iter()
            .any(|pass| matches!(pass.resolved, PassKindResolvedOnce::Draw(_)))
    }
}

/// One pass of a list resolved once, and the name it is refused under and
/// reports its GPU time by.
pub(super) struct PassResolvedOnce {
    pub(super) name: String,
    pub(super) resolved: PassKindResolvedOnce,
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
/// place of those it was resolved with.
#[derive(Debug, Clone, Default)]
pub(in super::super) struct FrameProgramTick {
    /// The call of the node's per-frame function the tick runs in, counted
    /// against the project's budget of frames in flight; `None` for a tick
    /// outside a frame, which is not counted.
    pub(in super::super) frame_number: Option<u64>,
    pub(in super::super) values_by_pass: HashMap<usize, PassValuesForOneTick>,
}

/// The values one pass runs with for one tick in place of those it was
/// resolved with, by the kind of pass that takes them; a copy and a mip-chain
/// fill take none.
#[derive(Debug, Clone)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no wire op carries the values a tick hands a pass, so only the tests hand them"
    )
)]
pub(in super::super) enum PassValuesForOneTick {
    Draw(DrawValuesForOneTick),
    Dispatch(DispatchValuesForOneTick),
}

impl PassValuesForOneTick {
    /// The kind of pass that takes these values, as the wire names it.
    pub(super) fn kind_named(&self) -> &'static str {
        match self {
            Self::Draw(_) => "draw",
            Self::Dispatch(_) => "dispatch",
        }
    }

    /// The values of a draw, `None` for those of any other pass.
    pub(super) fn of_a_draw(&self) -> Option<&DrawValuesForOneTick> {
        match self {
            Self::Draw(values) => Some(values),
            Self::Dispatch(_) => None,
        }
    }

    /// The values of a dispatch, `None` for those of any other pass.
    pub(super) fn of_a_dispatch(&self) -> Option<&DispatchValuesForOneTick> {
        match self {
            Self::Dispatch(values) => Some(values),
            Self::Draw(_) => None,
        }
    }
}

/// The values one draw runs with for one tick; each left out keeps the
/// resolved one.
#[derive(Debug, Clone, Default)]
pub(in super::super) struct DrawValuesForOneTick {
    /// The push-constant bytes.
    pub(in super::super) push_constants: Option<Vec<u8>>,
    /// The bytes of uniform buffers, each by its binding.
    pub(in super::super) uniform_buffers: Vec<UniformBufferFill>,
    /// The counts the draw reads by, which its geometry is checked against.
    pub(in super::super) draw_counts: Option<DrawCountsForOneTick>,
}

/// The values one dispatch runs with for one tick; each left out keeps the
/// resolved one.
#[derive(Debug, Clone, Default)]
pub(in super::super) struct DispatchValuesForOneTick {
    /// The push-constant bytes.
    pub(in super::super) push_constants: Option<Vec<u8>>,
    /// The group counts.
    pub(in super::super) group_count: Option<[u32; 3]>,
}

/// The counts one draw reads its vertices, indices and instances by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct DrawCountsForOneTick {
    pub(in super::super) vertex_count: u32,
    pub(in super::super) first_vertex: u32,
    pub(in super::super) index_count: u32,
    pub(in super::super) first_index: u32,
    pub(in super::super) vertex_offset: i32,
    pub(in super::super) instance_count: u32,
    pub(in super::super) first_instance: u32,
}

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

/// The kind of `pass`, as the wire names it, and the name its caller gave
/// it, taken out of it.
fn kind_and_given_name_taken_from(
    pass: &mut EscalateRequestPass,
) -> (&'static str, Option<String>) {
    let (kind, _) = pass.kind_and_given_name();
    let given_name = match pass {
        EscalateRequestPass::Draw(draw) => draw.name.take(),
        EscalateRequestPass::Dispatch(dispatch) => dispatch.name.take(),
        EscalateRequestPass::Copy(copy) => copy.name.take(),
        EscalateRequestPass::FillMipChain(fill) => fill.name.take(),
    };
    (kind, given_name)
}

/// Every place in the list's resources `pass` names.
fn places_in_the_list_named_by(pass: &EscalateRequestPass) -> Vec<u32> {
    match pass {
        EscalateRequestPass::Draw(draw) => draw
            .bindings
            .iter()
            .map(|binding| binding.resource)
            .chain(draw.color_targets.iter().map(|target| target.resource))
            .chain(draw.depth_target.iter().map(|target| target.resource))
            .chain(draw.vertex_buffers.iter().map(|buffer| buffer.resource))
            .chain(draw.index_buffer.iter().map(|buffer| buffer.resource))
            .collect(),
        EscalateRequestPass::Dispatch(dispatch) => dispatch
            .bindings
            .iter()
            .map(|binding| binding.resource)
            .collect(),
        EscalateRequestPass::Copy(copy) => vec![copy.source, copy.destination],
        EscalateRequestPass::FillMipChain(fill) => vec![fill.resource],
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

/// Resolve the list `request` once, everything about it that holds from one
/// tick to the next: each resource declared and refused as
/// [`declared_resources_of_a_list`] refuses it, and each pass, in the list's
/// order, refused under its name for any place it names outside the list's
/// resources, a decode, an unknown kernel, a binding that does not match the
/// shaders, and a draw's geometry out of bounds or its target's load op
/// naming a clear value it does not take. The helper's geometry buffers are
/// held, when the list draws, from its first draw's check through its last,
/// and each draw notes the refill generation it was checked under.
pub(in super::super) fn resolve_a_frame_program(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request: EscalateRequestRunPasses,
) -> Result<FrameProgramResolved> {
    let EscalateRequestRunPasses {
        resources,
        passes,
        frame_number: _,
        request_id: _,
    } = request;
    let host_gpu_context = sandbox.host_inner();
    let resources = declared_resources_of_a_list(resources)?;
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
    let pass_count = passes.len();
    let mut resolved_passes = Vec::with_capacity(pass_count);
    let mut passes_of_each_kind: HashMap<&'static str, usize> = HashMap::new();
    for mut pass in passes {
        let (kind, given_name) = kind_and_given_name_taken_from(&mut pass);
        let earlier_passes_of_its_kind = passes_of_each_kind.entry(kind).or_insert(0);
        let name = name_of_the_pass(given_name, kind, *earlier_passes_of_its_kind, pass_count);
        *earlier_passes_of_its_kind += 1;
        let resolved = places_in_the_list_named_by(&pass)
            .into_iter()
            .try_for_each(|resource| refuse_a_place_outside_the_list(resource, resources.len()))
            .and_then(|()| match pass {
                EscalateRequestPass::Draw(draw) => resolve_one_graphics_draw(
                    host_gpu_context,
                    registry,
                    geometry_buffers.get_or_insert_with(|| registry.hold_the_geometry_buffers()),
                    *draw,
                    &surface_id_the_helper_names,
                )
                .map(|draw| PassKindResolvedOnce::Draw(Box::new(draw))),
                EscalateRequestPass::Dispatch(dispatch) => {
                    resolve_one_dispatch(host_gpu_context, dispatch)
                        .map(PassKindResolvedOnce::Dispatch)
                }
                EscalateRequestPass::Copy(copy) => Ok(PassKindResolvedOnce::Copy {
                    source: copy.source,
                    destination: copy.destination,
                }),
                EscalateRequestPass::FillMipChain(fill) => Ok(PassKindResolvedOnce::FillMipChain {
                    resource: fill.resource,
                }),
            })
            .map_err(|refusal| refused_in(&name, refusal))?;
        resolved_passes.push(PassResolvedOnce { name, resolved });
    }
    Ok(FrameProgramResolved {
        resources,
        passes: resolved_passes,
    })
}
