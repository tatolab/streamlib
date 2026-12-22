// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each lowered pass reads and writes, as the render graph plans its
//! barriers from it.

use super::super::pass_declaration::{AccessUsage, PassDeclaration, PassKind, ResourceAccess};
use super::super::render_graph_compile::{
    GraphAccessKind, GraphPassKind, kind_of_the_access, shader_stages_of,
};
use super::{BoundResource, PassListBoundForOneSubmission};
use crate::core::error::{Error, Result};
use crate::host_rhi::HostTextureExt;
use crate::vulkan::rhi::VulkanStage;
use std::ops::Range;

/// One access a lowered pass makes, of the resource it is bound to.
pub(crate) struct LoweredAccess {
    pub(crate) surface_id: String,
    pub(crate) resource: BoundResource,
    pub(crate) kind: GraphAccessKind,
    pub(crate) shader_stages: VulkanStage,
    pub(crate) levels: Range<u32>,
    pub(crate) layers: Range<u32>,
    /// Whether those levels and layers hold texels the pass does not reach.
    pub(crate) leaves_texels_alone: bool,
}

/// Every access `pass` declares, bound by `bound`, its targets last: the
/// color targets by the location each is drawn at, then the depth target.
pub(super) fn the_accesses_of(
    bound: &PassListBoundForOneSubmission,
    pass: &PassDeclaration,
) -> Result<Vec<LoweredAccess>> {
    let pass_kind = GraphPassKind::of_the_declared(&pass.kind);
    let mut declared: Vec<&ResourceAccess> = pass.accesses.iter().collect();
    declared.sort_by_key(|access| match access.usage {
        AccessUsage::ColorTarget { location } => (1, location),
        AccessUsage::DepthTarget => (2, 0),
        _ => (0, 0),
    });
    declared
        .into_iter()
        .map(|access| {
            let (surface_id, resource) = bound.bound_of_the_access(access)?;
            refuse_subresources_the_bound_texture_does_not_hold(surface_id, access, resource)?;
            let (levels, layers) = the_subresources_reached(access, resource, pass_kind);
            Ok(LoweredAccess {
                surface_id: surface_id.clone(),
                resource: resource.clone(),
                kind: kind_of_the_access(access, pass_kind),
                shader_stages: shader_stages_of(access.stages),
                levels,
                layers,
                leaves_texels_alone: a_draw_leaves_texels_alone(access, resource, &pass.kind),
            })
        })
        .collect()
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

/// The levels and array layers of `resource`'s image that `access` reaches.
/// A copy names one level of its sides but reaches every level and face the
/// two share, and a volume's slices are drawn as layers though its image has
/// one.
fn the_subresources_reached(
    access: &ResourceAccess,
    resource: &BoundResource,
    pass_kind: GraphPassKind,
) -> (Range<u32>, Range<u32>) {
    let BoundResource::Texture(registration) = resource else {
        return (0..1, 0..1);
    };
    let texture = registration.texture().vulkan_inner();
    let every_level = 0..texture.mip_level_count();
    let every_layer = 0..texture.array_layer_count();
    if pass_kind == GraphPassKind::Copy {
        return (every_level, every_layer);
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
        AccessUsage::ColorTarget { .. } | AccessUsage::DepthTarget,
        BoundResource::Texture(registration),
    ) = (pass_kind, access.usage, resource)
    else {
        return false;
    };
    let texture = registration.texture();
    texture.shape().drawable_layer_count() > texture.shape().array_layer_count()
        || texture
            .vulkan_inner()
            .mip_level_extent(access.subresources.mip_levels.start)
            != raster.extent
}
