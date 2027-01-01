// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The extension a draw shades some tiles of its picture at a coarser rate
//! through.

use std::ffi::{CStr, c_char};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE;

/// Push `VK_KHR_fragment_shading_rate` onto `device_extensions` where the
/// device offers it and reads the rate of each tile of
/// [`PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE`] pixels from a texture, and say
/// whether it does.
pub(super) fn enable_shading_rates_of_tiles_if_present(
    instance: &vulkanalia::Instance,
    physical_device: vk::PhysicalDevice,
    available_device_ext_names: &[&CStr],
    device_extensions: &mut Vec<*const c_char>,
) -> bool {
    let shading_rate_ext = c"VK_KHR_fragment_shading_rate";
    let served = available_device_ext_names.contains(&shading_rate_ext)
        && shades_tiles_at_rates_of_their_own(instance, physical_device);
    if served {
        device_extensions.push(shading_rate_ext.as_ptr());
    }
    tracing::info!(
        served,
        "Vulkan shading rates of tiles (VK_KHR_fragment_shading_rate)"
    );
    served
}

/// Whether the device, which offers the extension, serves rates read from a
/// texture beside the pipeline's own, one for each such tile.
fn shades_tiles_at_rates_of_their_own(
    instance: &vulkanalia::Instance,
    physical_device: vk::PhysicalDevice,
) -> bool {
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
    let smallest = limits.min_fragment_shading_rate_attachment_texel_size;
    let largest = limits.max_fragment_shading_rate_attachment_texel_size;
    let tile = PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE;
    served.attachment_fragment_shading_rate == vk::TRUE
        && served.pipeline_fragment_shading_rate == vk::TRUE
        && (smallest.width..=largest.width).contains(&tile)
        && (smallest.height..=largest.height).contains(&tile)
}
