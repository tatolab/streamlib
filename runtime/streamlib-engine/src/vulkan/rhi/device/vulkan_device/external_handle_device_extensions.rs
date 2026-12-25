// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::ffi::{CStr, c_char};

use streamlib_consumer_rhi::opaque_handle::{
    OPAQUE_HANDLE_MEMORY_EXTENSION, OPAQUE_HANDLE_SEMAPHORE_EXTENSION,
};

/// The extensions a device was created with for handing memory and semaphores
/// to another process or API.
#[derive(Default)]
pub(super) struct ExternalHandleDeviceExtensionsEnabled {
    pub(super) has_external_memory: bool,
    pub(super) has_external_semaphore_handles: bool,
    #[cfg(target_os = "linux")]
    pub(super) has_external_memory_dma_buf: bool,
    #[cfg(target_os = "linux")]
    pub(super) has_image_drm_format_modifier: bool,
    #[cfg(target_os = "linux")]
    pub(super) has_acquire_unmodified: bool,
    #[cfg(target_os = "linux")]
    pub(super) has_external_memory_host: bool,
}

/// Whether the device advertises `extension`, which is then enabled.
fn enable_where_advertised(
    extension: &'static CStr,
    available_device_ext_names: &[&CStr],
    device_extensions: &mut Vec<*const c_char>,
) -> bool {
    let advertised = available_device_ext_names.contains(&extension);
    if advertised {
        device_extensions.push(extension.as_ptr());
    }
    tracing::info!(advertised, "{}", extension.to_string_lossy());
    advertised
}

/// Every extension here is optional: one the device does not advertise is
/// left out, and what needs it is refused where it is asked for.
#[cfg(target_os = "linux")]
pub(super) fn enable_the_external_handle_extensions_the_device_advertises(
    available_device_ext_names: &[&CStr],
    device_extensions: &mut Vec<*const c_char>,
) -> ExternalHandleDeviceExtensionsEnabled {
    let external_memory_ext = c"VK_KHR_external_memory";
    let external_memory_fd_ext = OPAQUE_HANDLE_MEMORY_EXTENSION.name.as_cstr();
    if !(available_device_ext_names.contains(&external_memory_ext)
        && available_device_ext_names.contains(&external_memory_fd_ext))
    {
        tracing::info!("Vulkan external memory extensions not available");
        return ExternalHandleDeviceExtensionsEnabled::default();
    }
    device_extensions.push(external_memory_ext.as_ptr());
    device_extensions.push(external_memory_fd_ext.as_ptr());

    let mut enable = |extension| {
        enable_where_advertised(extension, available_device_ext_names, device_extensions)
    };
    ExternalHandleDeviceExtensionsEnabled {
        has_external_memory: true,
        has_external_memory_dma_buf: enable(c"VK_EXT_external_memory_dma_buf"),
        has_image_drm_format_modifier: enable(c"VK_EXT_image_drm_format_modifier"),
        has_external_semaphore_handles: enable(OPAQUE_HANDLE_SEMAPHORE_EXTENSION.name.as_cstr()),
        // Lets an acquire barrier keep what the producer wrote. Without it,
        // `acquire_from_foreign` bridges UNDEFINED → target, which the spec
        // lets discard the content and NVIDIA's Linux driver keeps.
        has_acquire_unmodified: enable(c"VK_EXT_external_memory_acquire_unmodified"),
        // Imports a host mapping as device memory, so a compute pass writes
        // another driver's buffer in place.
        has_external_memory_host: enable(c"VK_EXT_external_memory_host"),
    }
}

/// Both extensions are optional: one the device does not advertise is left
/// out, and what needs it is refused where it is asked for.
#[cfg(target_os = "windows")]
pub(super) fn enable_the_external_handle_extensions_the_device_advertises(
    available_device_ext_names: &[&CStr],
    device_extensions: &mut Vec<*const c_char>,
) -> ExternalHandleDeviceExtensionsEnabled {
    let mut enable = |extension| {
        enable_where_advertised(extension, available_device_ext_names, device_extensions)
    };
    ExternalHandleDeviceExtensionsEnabled {
        has_external_memory: enable(OPAQUE_HANDLE_MEMORY_EXTENSION.name.as_cstr()),
        has_external_semaphore_handles: enable(OPAQUE_HANDLE_SEMAPHORE_EXTENSION.name.as_cstr()),
    }
}
