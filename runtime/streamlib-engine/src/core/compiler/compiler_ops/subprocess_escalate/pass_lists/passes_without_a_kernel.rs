// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The passes of a list that run no kernel, each declared over the surfaces it
//! names: a clear, a copy and a mip-chain fill.

use super::super::graphics::every_subresource_of;
use super::super::surface_bound_kernel_binding::TexturesResolvedOnce;
use super::resources_of_a_list::FrameCopiedToBeSampled;
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, PassDeclaration, PassKind, PassStages, ResourceAccess,
    SubresourceRange,
};
use crate::core::context::surfaces_and_their_stores::surface_backing_resolution::ResolvedSurfaceBacking;
use crate::core::context::{BoundResource, GpuContext, PassListBoundForOneSubmission};
use crate::core::error::{Error, Result};

/// Resolve the texture `surface_id` names through `textures_resolved` and
/// declare the clear of every level and layer of it to `value` as the clear
/// pass `name` of `bound`'s list.
pub(super) fn declare_a_clear(
    host_gpu_context: &GpuContext,
    surface_id: &str,
    value: ClearValue,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
) -> Result<PassDeclaration> {
    let registration = textures_resolved.resolve(host_gpu_context, surface_id)?;
    let every_subresource = every_subresource_of(registration.texture());
    let resource =
        bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration.clone()));
    Ok(PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Clear(value),
        accesses: vec![
            ResourceAccess::of(
                resource,
                AccessUsage::TransferDestination,
                PassStages::TRANSFER,
            )
            .of_subresources(every_subresource),
        ],
    })
}

/// Resolve a copy of `source_surface_id` into `destination_surface_id`, each
/// texture through `textures_resolved`, which the list's other passes resolve
/// theirs through too, and declare it as the copy pass `name` of `bound`'s
/// list, each side bound to the backing it resolved to. A source that is a
/// pixel buffer is noted, once, in `pixel_buffers_copied_out_of`.
pub(super) fn declare_a_copy(
    host_gpu_context: &GpuContext,
    source_surface_id: &str,
    destination_surface_id: &str,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
    pixel_buffers_copied_out_of: &mut Vec<String>,
) -> Result<PassDeclaration> {
    let mut copy =
        host_gpu_context.resolve_a_surface_copy(source_surface_id, destination_surface_id)?;
    copy.share_texture_registrations(|surface_id| {
        textures_resolved.resolve(host_gpu_context, surface_id)
    })?;
    let [source, destination] = copy.into_surface_ids_and_backings();
    if matches!(source.1, ResolvedSurfaceBacking::PixelBuffer(_))
        && !pixel_buffers_copied_out_of.contains(&source.0)
    {
        pixel_buffers_copied_out_of.push(source.0.clone());
    }
    let mut side = |(surface_id, backing): (String, ResolvedSurfaceBacking), usage| {
        let resource = bound.resource_of_the_surface(&surface_id, backing.into());
        ResourceAccess::of(resource, usage, PassStages::TRANSFER)
    };
    let accesses = vec![
        side(source, AccessUsage::TransferSource),
        side(destination, AccessUsage::TransferDestination),
    ];
    Ok(PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Copy,
        accesses,
    })
}

/// Resolve the texture `surface_id` names through `textures_resolved` and
/// declare the fill of its mip chain from level 0, in every layer, as the
/// mip-chain fill pass `name` of `bound`'s list; refused for a texture of one
/// level, which holds no chain to fill.
pub(super) fn declare_a_mip_chain_fill(
    host_gpu_context: &GpuContext,
    surface_id: &str,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
) -> Result<PassDeclaration> {
    let registration = textures_resolved.resolve(host_gpu_context, surface_id)?;
    let texture = registration.texture();
    let mip_level_count = texture.mip_level_count();
    if mip_level_count < 2 {
        return Err(Error::GpuError(format!(
            "surface {surface_id} has one mip level, so it has no chain to fill; acquire it \
             with a mip_level_count above 1"
        )));
    }
    let every_layer = 0..texture.shape().drawable_layer_count();
    let resource =
        bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration.clone()));
    Ok(PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::MipChainFill,
        accesses: vec![
            ResourceAccess::of(resource, AccessUsage::TransferSource, PassStages::TRANSFER)
                .of_subresources(SubresourceRange {
                    mip_levels: 0..1,
                    array_layers: every_layer.clone(),
                }),
            ResourceAccess::of(
                resource,
                AccessUsage::TransferDestination,
                PassStages::TRANSFER,
            )
            .of_subresources(SubresourceRange {
                mip_levels: 1..mip_level_count,
                array_layers: every_layer,
            }),
        ],
    })
}

/// Refuse a copy into the resource at `destination` where it is an import that
/// reads its frame through a copy: what is written there reaches no one.
pub(super) fn refuse_a_copy_into_an_import_sampled_from_a_copy(
    frames_copied_first: &[FrameCopiedToBeSampled],
    destination: u32,
) -> Result<()> {
    if frames_copied_first
        .iter()
        .any(|copied| copied.resource == destination)
    {
        return Err(Error::GpuError(format!(
            "the imported resource {destination} is read through a copy this tick, so nothing \
             written to it would reach its frame"
        )));
    }
    Ok(())
}
