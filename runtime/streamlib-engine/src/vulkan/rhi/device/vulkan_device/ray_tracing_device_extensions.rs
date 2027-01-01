// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The ray-tracing extensions a device enables: the pipeline chain, all four or
//! none, and the inline ray queries beside it.

use std::ffi::{CStr, c_char};

/// Push the four ray-tracing pipeline extensions onto `device_extensions` when
/// `available_device_ext_names` offers every one, and say whether it did. The
/// engine exposes no partial ray-tracing support, and a device without it never
/// has the feature structs chained in to fail its creation.
pub(super) fn enable_the_ray_tracing_pipeline_extensions_if_all_are_present(
    available_device_ext_names: &[&CStr],
    device_extensions: &mut Vec<*const c_char>,
) -> bool {
    let accel_struct_ext = c"VK_KHR_acceleration_structure";
    let rt_pipeline_ext = c"VK_KHR_ray_tracing_pipeline";
    let deferred_host_ext = c"VK_KHR_deferred_host_operations";
    let pipeline_library_ext = c"VK_KHR_pipeline_library";
    let all_present = available_device_ext_names.contains(&accel_struct_ext)
        && available_device_ext_names.contains(&rt_pipeline_ext)
        && available_device_ext_names.contains(&deferred_host_ext)
        && available_device_ext_names.contains(&pipeline_library_ext);
    if all_present {
        device_extensions.push(accel_struct_ext.as_ptr());
        device_extensions.push(rt_pipeline_ext.as_ptr());
        device_extensions.push(deferred_host_ext.as_ptr());
        device_extensions.push(pipeline_library_ext.as_ptr());
        tracing::info!(
            "Vulkan ray-tracing extensions enabled \
             (acceleration_structure + ray_tracing_pipeline + \
              deferred_host_operations + pipeline_library)"
        );
    } else {
        tracing::info!(
            "Vulkan ray-tracing extensions not available \
             (accel_struct={}, rt_pipeline={}, deferred_host={}, \
              pipeline_library={})",
            available_device_ext_names.contains(&accel_struct_ext),
            available_device_ext_names.contains(&rt_pipeline_ext),
            available_device_ext_names.contains(&deferred_host_ext),
            available_device_ext_names.contains(&pipeline_library_ext),
        );
    }
    all_present
}

/// Push `VK_KHR_ray_query` onto `device_extensions` when
/// `available_device_ext_names` offers it, and say whether it did. A device
/// enables it only beside the ray-tracing pipeline chain, which carries the
/// acceleration structures a query traces through.
pub(super) fn enable_inline_ray_queries_if_present(
    available_device_ext_names: &[&CStr],
    device_extensions: &mut Vec<*const c_char>,
) -> bool {
    let ray_query_ext = c"VK_KHR_ray_query";
    let present = available_device_ext_names.contains(&ray_query_ext);
    if present {
        device_extensions.push(ray_query_ext.as_ptr());
    }
    tracing::info!(present, "Vulkan inline ray queries (VK_KHR_ray_query)");
    present
}
