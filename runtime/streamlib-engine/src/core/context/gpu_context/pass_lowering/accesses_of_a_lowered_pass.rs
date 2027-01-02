// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each lowered pass reads and writes, as the render graph plans its
//! barriers from it.

use super::super::pass_declaration::{
    AccessUsage, DeclaredResource, PassDeclaration, PassKind, ResourceAccess,
};
use super::super::render_graph_compile::{
    AfterTheGraph, GraphAccessKind, GraphPassKind, kind_of_the_access, shader_stages_of,
};
use super::{BoundResource, PassListBoundForOneSubmission, ResourceBoundUnderItsSurfaceId};
use crate::core::error::{Error, Result};
use crate::host_rhi::HostTextureExt;
use crate::vulkan::rhi::VulkanStage;
use std::ops::Range;
use std::sync::Arc;

/// One access a lowered pass makes, of the resource it is bound to.
pub(crate) struct LoweredAccess {
    bound: Arc<ResourceBoundUnderItsSurfaceId>,
    /// The place in the list's table of the resource, which alone names it;
    /// `None` for a temporal history, whose two views share one place.
    pub(crate) place_in_the_list: Option<usize>,
    pub(crate) kind: GraphAccessKind,
    pub(crate) shader_stages: VulkanStage,
    pub(crate) levels: Range<u32>,
    pub(crate) layers: Range<u32>,
    /// Whether those levels and layers hold texels the pass does not reach.
    pub(crate) leaves_texels_alone: bool,
    /// The slice of a volume it draws into, whose image has the one layer.
    pub(crate) volume_slice: Option<u32>,
    /// What reads the resource once the list has run, for all this access
    /// says of it.
    pub(crate) after_the_list: AfterTheGraph,
}

impl LoweredAccess {
    pub(crate) fn surface_id(&self) -> &str {
        &self.bound.surface_id
    }

    pub(crate) fn resource(&self) -> &BoundResource {
        &self.bound.resource
    }
}

/// Every access `pass` declares, bound by `bound`, its targets last: the
/// color targets by the location each is drawn at, then the depth target.
/// A resource sampled again over the same levels and layers, as each element
/// of a texture array left at its default is, is one access in every stage
/// that samples it.
pub(super) fn the_accesses_of(
    bound: &PassListBoundForOneSubmission,
    pass: &PassDeclaration,
) -> Result<Vec<LoweredAccess>> {
    let pass_kind = GraphPassKind::of_the_declared(&pass.kind);
    let copies_between_two_textures =
        pass_kind == GraphPassKind::Copy && every_side_is_a_texture(bound, pass)?;
    let mut declared: Vec<&ResourceAccess> = pass.accesses.iter().collect();
    declared.sort_by_key(|access| match access.usage {
        AccessUsage::ColorTarget { location } => (1, location),
        AccessUsage::DepthTarget | AccessUsage::DepthTargetOnlyTested => (2, 0),
        _ => (0, 0),
    });
    let mut lowered: Vec<LoweredAccess> = Vec::with_capacity(declared.len());
    // By the resource's index: its first sampled read, and that one's place
    // in `lowered`.
    let mut first_sampled_read_of: Vec<Option<(&ResourceAccess, usize)>> =
        vec![None; bound.bound.len()];
    for access in declared {
        let is_sampled = matches!(access.usage, AccessUsage::SampledRead { .. });
        let resource_index = access.resource.value() as usize;
        if is_sampled
            && let Some(Some((first, place))) = first_sampled_read_of.get(resource_index)
            && first.history == access.history
            && first.subresources == access.subresources
        {
            lowered[*place].shader_stages |= shader_stages_of(access.stages);
            continue;
        }
        if is_sampled && let Some(first) = first_sampled_read_of.get_mut(resource_index) {
            first.get_or_insert((access, lowered.len()));
        }
        let bound_to = bound.bound_of_the_access(access)?;
        let (surface_id, resource) = (&bound_to.surface_id, &bound_to.resource);
        refuse_subresources_the_bound_texture_does_not_hold(surface_id, access, resource)?;
        let (levels, layers) =
            the_subresources_reached(access, resource, pass_kind, copies_between_two_textures);
        let kind = kind_of_the_access(access, pass_kind);
        lowered.push(LoweredAccess {
            bound: Arc::clone(bound_to),
            place_in_the_list: access.history.is_none().then_some(resource_index),
            kind,
            shader_stages: shader_stages_of(access.stages),
            levels,
            layers,
            leaves_texels_alone: a_draw_leaves_texels_alone(access, resource, &pass.kind),
            volume_slice: the_volume_slice_drawn(access, resource),
            after_the_list: what_follows_the_list(
                bound.list().resources().get(access.resource),
                resource,
                kind,
            ),
        });
    }
    Ok(lowered)
}

/// What reads `resource`, declared as `declared`, once a list accessing it as
/// `kind` says has run: a transient nothing, and an export or a buffer the
/// list writes, its later readers.
fn what_follows_the_list(
    declared: Option<&DeclaredResource>,
    resource: &BoundResource,
    kind: GraphAccessKind,
) -> AfterTheGraph {
    match (declared, resource) {
        (Some(DeclaredResource::Transient(_)), _) => AfterTheGraph::HeldForThePassesAlone,
        (Some(DeclaredResource::Exported(_)), _)
        | (
            _,
            BoundResource::StorageBuffer(_)
            | BoundResource::GeometryBuffer(_)
            | BoundResource::PixelBuffer(_)
            | BoundResource::AccelerationStructure(_),
        ) if kind.writes() || kind == GraphAccessKind::DepthTargetOnlyTested => {
            AfterTheGraph::LeftForLaterReaders
        }
        _ => AfterTheGraph::KeptAsLeft,
    }
}

/// Refuse `access` where it names a level or layer the texture `surface_id`
/// resolves to does not hold: an imported surface's shape arrives with it, so
/// the declaration checks its accesses only against the most any texture
/// holds, and the render graph keeps a state for each subresource there is.
fn refuse_subresources_the_bound_texture_does_not_hold(
    surface_id: &str,
    access: &ResourceAccess,
    resource: &BoundResource,
) -> Result<()> {
    let BoundResource::Texture(registration) = resource else {
        return Ok(());
    };
    let texture = registration.texture();
    let mip_levels = texture.mip_level_count();
    let array_layers = texture.shape().drawable_layer_count();
    let subresources = &access.subresources;
    if subresources.mip_levels.end <= mip_levels && subresources.array_layers.end <= array_layers {
        return Ok(());
    }
    Err(Error::GpuError(format!(
        "{} of surface {surface_id:?} names {subresources}, and its texture holds {mip_levels} \
         mip level(s) of {array_layers} array layer(s)",
        access.usage
    )))
}

/// Whether `pass` names nothing but textures.
fn every_side_is_a_texture(
    bound: &PassListBoundForOneSubmission,
    pass: &PassDeclaration,
) -> Result<bool> {
    for access in &pass.accesses {
        let bound_to = bound.bound_of_the_access(access)?;
        if !matches!(bound_to.resource, BoundResource::Texture(_)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The levels and array layers of `resource`'s image that `access` reaches,
/// whatever level a copy or a clear names. A clear, and a copy between two
/// textures, reach every level and face; a copy with a buffer on a side
/// reaches level 0 of layer 0 alone, all the pixels a buffer holds, and every
/// level of a block-compressed texture, whose blocks the buffer holds. A volume's
/// slices are drawn as layers though its image has one.
fn the_subresources_reached(
    access: &ResourceAccess,
    resource: &BoundResource,
    pass_kind: GraphPassKind,
    copies_between_two_textures: bool,
) -> (Range<u32>, Range<u32>) {
    let BoundResource::Texture(registration) = resource else {
        return (0..1, 0..1);
    };
    let texture = registration.texture().vulkan_inner();
    let every_level = 0..texture.mip_level_count();
    let every_layer = 0..texture.array_layer_count();
    match pass_kind {
        GraphPassKind::Clear => return (every_level, every_layer),
        GraphPassKind::Copy if copies_between_two_textures => return (every_level, every_layer),
        GraphPassKind::Copy if registration.texture().format().is_block_compressed() => {
            return (every_level, every_layer);
        }
        GraphPassKind::Copy => return (0..1, 0..1),
        GraphPassKind::Raster { .. }
        | GraphPassKind::Compute
        | GraphPassKind::MipChainFill
        | GraphPassKind::MeshesBuiltAgain => {}
    }
    if every_layer.end == 1 {
        return (access.subresources.mip_levels.clone(), every_layer);
    }
    (
        access.subresources.mip_levels.clone(),
        access.subresources.array_layers.clone(),
    )
}

/// Whether `access` is a target of a draw that reaches only some texels of
/// the level and layer it names: one slice of a volume of more, or an extent
/// smaller than the level.
fn a_draw_leaves_texels_alone(
    access: &ResourceAccess,
    resource: &BoundResource,
    pass_kind: &PassKind,
) -> bool {
    let (
        PassKind::Raster(raster),
        AccessUsage::ColorTarget { .. }
        | AccessUsage::DepthTarget
        | AccessUsage::DepthTargetOnlyTested,
        BoundResource::Texture(registration),
    ) = (pass_kind, access.usage, resource)
    else {
        return false;
    };
    let texture = registration.texture();
    the_volume_slice_drawn(access, resource).is_some()
        || texture
            .vulkan_inner()
            .mip_level_extent(access.subresources.mip_levels.start)
            != raster.extent
}

/// The slice `access` draws into of a volume of more than one, whose image
/// has the one layer; `None` for any other access.
fn the_volume_slice_drawn(access: &ResourceAccess, resource: &BoundResource) -> Option<u32> {
    let (
        AccessUsage::ColorTarget { .. }
        | AccessUsage::DepthTarget
        | AccessUsage::DepthTargetOnlyTested,
        BoundResource::Texture(registration),
    ) = (access.usage, resource)
    else {
        return None;
    };
    let shape = registration.texture().shape();
    (shape.drawable_layer_count() > shape.array_layer_count())
        .then_some(access.subresources.array_layers.start)
}
