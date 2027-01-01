// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The texture of the rate a draw shades each tile of its picture at.

use crate::core::context::pass_declaration::{AccessUsage, PassStages, ResourceAccess};
use crate::core::context::{
    BoundResource, GpuContext, PassListBoundForOneSubmission, TextureRegistration,
};
use crate::core::error::{Error, Result};
use crate::core::rhi::{PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE, TextureFormat};
use crate::host_rhi::HostGpuDeviceExt;

/// A draw over `extent` reading the rate it shades each tile at from the
/// texture `named` holds beside its surface id; `None` on a device that serves
/// no rates, where the draw shades every pixel. Refused on every device for a
/// texture of another format, or holding no rate for some tile.
pub(super) fn rates_shaded_at(
    host_gpu_context: &GpuContext,
    named: (&str, TextureRegistration),
    extent: (u32, u32),
    bound: &mut PassListBoundForOneSubmission,
) -> Result<Option<ResourceAccess>> {
    let (surface_id, registration) = named;
    let texture = registration.texture();
    let across = extent.0.div_ceil(PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE);
    let down = extent.1.div_ceil(PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE);
    if texture.format() != TextureFormat::R8Unorm
        || texture.width() < across
        || texture.height() < down
    {
        return Err(Error::GpuError(format!(
            "the shading rates {surface_id:?} are a {}x{} {} texture, and a draw over {}x{} pixels \
             reads a {} one of at least {across}x{down}, a texel for each \
             {PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE}x{PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE} \
             pixels",
            texture.width(),
            texture.height(),
            texture.format().wire_name(),
            extent.0,
            extent.1,
            TextureFormat::R8Unorm.wire_name(),
        )));
    }
    if !host_gpu_context
        .device()
        .vulkan_device()
        .shades_tiles_at_rates_of_their_own()
    {
        return Ok(None);
    }
    let resource = bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration));
    Ok(Some(ResourceAccess::of(
        resource,
        AccessUsage::ShadingRates,
        PassStages::SHADING_RATE_ATTACHMENT,
    )))
}
