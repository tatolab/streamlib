// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The extension a draw shades some tiles of its picture at a coarser rate
//! through.

use std::ffi::{CStr, c_char};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

/// The pixels across and down one texel of a shading rate picture covers on a
/// device that shades tiles at rates of their own.
pub(crate) type ShadingRateTile = (u32, u32);

/// Push `VK_KHR_fragment_shading_rate` onto `device_extensions` where the
/// device offers it and a picture's tiles may each be shaded at a rate read
/// from a texture, and say how large a tile is; `None` where it does not.
pub(super) fn enable_shading_rates_of_tiles_if_present(
    instance: &vulkanalia::Instance,
    physical_device: vk::PhysicalDevice,
    available_device_ext_names: &[&CStr],
    device_extensions: &mut Vec<*const c_char>,
) -> Option<ShadingRateTile> {
    let shading_rate_ext = c"VK_KHR_fragment_shading_rate";
    let tile = available_device_ext_names
        .contains(&shading_rate_ext)
        .then(|| shading_rate_tile_of(instance, physical_device))
        .flatten();
    if tile.is_some() {
        device_extensions.push(shading_rate_ext.as_ptr());
    }
    tracing::info!(
        ?tile,
        "Vulkan shading rates of tiles (VK_KHR_fragment_shading_rate)"
    );
    tile
}

/// The smallest tile the device reads a shading rate for, where its
/// attachment and pipeline shading rates are both served.
fn shading_rate_tile_of(
    instance: &vulkanalia::Instance,
    physical_device: vk::PhysicalDevice,
) -> Option<ShadingRateTile> {
    let mut served = vk::PhysicalDeviceFragmentShadingRateFeaturesKHR::default();
    let mut features = vk::PhysicalDeviceFeatures2::builder().push_next(&mut served);
    let mut limits = vk::PhysicalDeviceFragmentShadingRatePropertiesKHR::default();
    let mut properties = vk::PhysicalDeviceProperties2::builder().push_next(&mut limits);
    // SAFETY: the device offers the extension both structs are defined by, and
    // each outlives the call that fills it.
    unsafe {
        instance.get_physical_device_features2(physical_device, &mut features);
        instance.get_physical_device_properties2(physical_device, &mut properties);
    }
    let tile = limits.min_fragment_shading_rate_attachment_texel_size;
    (served.attachment_fragment_shading_rate == vk::TRUE
        && served.pipeline_fragment_shading_rate == vk::TRUE
        && tile.width > 0
        && tile.height > 0)
        .then_some((tile.width, tile.height))
}
