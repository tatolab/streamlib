// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A fill of a texture's mip chain, lowered.

use super::super::pass_declaration::{AccessUsage, ResourceAccess};
use super::{BoundResource, PassListBoundForOneSubmission};
use crate::core::context::texture_pools_and_rings::texture_registration::TextureRegistration;
use crate::core::error::{Error, Result};

/// A mip-chain fill lowered: the texture whose levels below level 0 are each
/// filled from the one before, and the surface id it was bound under.
pub(crate) struct LoweredMipChainFill {
    pub(crate) surface_id: String,
    pub(crate) registration: TextureRegistration,
}

/// The mip-chain fill `accesses` name: every level below level 0 of every
/// layer of one texture, filled from level 0, refused for a texture of one
/// level, which holds no chain to fill.
pub(super) fn lower_a_mip_chain_fill(
    bound: &PassListBoundForOneSubmission,
    accesses: &[ResourceAccess],
) -> Result<LoweredMipChainFill> {
    let source = accesses
        .iter()
        .find(|access| access.usage == AccessUsage::TransferSource)
        .ok_or_else(|| Error::GpuError("the mip-chain fill names no level to fill from".into()))?;
    let (surface_id, resource) = bound.bound_of_the_access(source)?;
    let BoundResource::Texture(registration) = resource else {
        return Err(Error::GpuError(format!(
            "surface {surface_id} is no texture, so it has no mip chain to fill"
        )));
    };
    let texture = registration.texture();
    let mip_level_count = texture.mip_level_count();
    if mip_level_count < 2 {
        return Err(Error::GpuError(format!(
            "surface {surface_id} has one mip level, so it has no chain to fill; acquire it \
             with a mip_level_count above 1"
        )));
    }
    let fills_the_whole_chain = accesses.iter().all(|access| {
        let layers_of_the_texture = 0..texture.shape().drawable_layer_count();
        let levels = if access.usage == AccessUsage::TransferSource {
            0..1
        } else {
            1..mip_level_count
        };
        access.subresources.mip_levels == levels
            && access.subresources.array_layers == layers_of_the_texture
    });
    if !fills_the_whole_chain {
        return Err(Error::GpuError(format!(
            "the fill of surface {surface_id} names part of its chain; a fill reads level 0 of \
             every layer and fills every level below it"
        )));
    }
    Ok(LoweredMipChainFill {
        surface_id: surface_id.clone(),
        registration: registration.clone(),
    })
}
