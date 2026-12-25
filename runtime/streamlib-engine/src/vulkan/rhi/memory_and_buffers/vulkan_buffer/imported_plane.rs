// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One plane of another allocation's memory imported as a mapped buffer.

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::{Error, Result};
use crate::vulkan::rhi::HostVulkanDevice;

use super::TRANSFER_AND_STORAGE_BUFFER_USAGE;

/// One plane past the first of a multi-plane DMA-BUF import, such as the UV
/// allocation of a disjoint NV12 picture. The buffer itself holds plane 0.
pub(super) struct VulkanImportedPlane {
    pub(super) buffer: vk::Buffer,
    pub(super) memory: vk::DeviceMemory,
    pub(super) mapped_ptr: *mut u8,
    pub(super) size: vk::DeviceSize,
}

/// Create a `VkBuffer` of `effective_size` for external memory of
/// `vk_handle_type`, bind the memory `import_memory` imports for it, and map
/// it. `import_memory` is handed the buffer's requirements and the
/// allocation size — `effective_size` or the requirements' size, whichever
/// is larger. Every failure unwinds what was created before it; an fd the
/// closure owns closes with it when `vkCreateBuffer` fails before it runs.
pub(super) fn create_bind_and_map_imported_plane(
    vulkan_device: &Arc<HostVulkanDevice>,
    effective_size: vk::DeviceSize,
    vk_handle_type: vk::ExternalMemoryHandleTypeFlags,
    import_memory: impl FnOnce(&vk::MemoryRequirements, vk::DeviceSize) -> Result<vk::DeviceMemory>,
) -> Result<VulkanImportedPlane> {
    let device = vulkan_device.device();
    let mut external_buffer_info = vk::ExternalMemoryBufferCreateInfo::builder()
        .handle_types(vk_handle_type)
        .build();
    let buffer_info = vk::BufferCreateInfo::builder()
        .size(effective_size)
        .usage(TRANSFER_AND_STORAGE_BUFFER_USAGE)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .push_next(&mut external_buffer_info)
        .build();

    let buffer = unsafe { device.create_buffer(&buffer_info, None) }.map_err(|e| {
        Error::GpuError(format!(
            "HostVulkanBuffer: vkCreateBuffer for an imported {vk_handle_type:?} plane failed: {e}"
        ))
    })?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let alloc_size = effective_size.max(requirements.size);

    let memory = import_memory(&requirements, alloc_size)
        .inspect_err(|_| unsafe { device.destroy_buffer(buffer, None) })?;

    if let Err(e) = unsafe { device.bind_buffer_memory(buffer, memory, 0) } {
        vulkan_device.free_imported_memory(memory);
        unsafe { device.destroy_buffer(buffer, None) };
        return Err(Error::GpuError(format!(
            "HostVulkanBuffer: vkBindBufferMemory for an imported {vk_handle_type:?} plane \
             failed: {e}"
        )));
    }

    let mapped_ptr = vulkan_device
        .map_imported_memory(memory, effective_size)
        .inspect_err(|_| {
            vulkan_device.free_imported_memory(memory);
            unsafe { device.destroy_buffer(buffer, None) };
        })?;

    Ok(VulkanImportedPlane {
        buffer,
        memory,
        mapped_ptr,
        size: effective_size,
    })
}

/// Partial-unwind helper for [`HostVulkanBuffer::from_dma_buf_fds`] —
/// tears down one already-imported plane when a later plane fails.
pub(super) fn teardown_imported_plane(
    vulkan_device: &Arc<HostVulkanDevice>,
    plane: VulkanImportedPlane,
) {
    unsafe {
        vulkan_device.device().destroy_buffer(plane.buffer, None);
    }
    vulkan_device.unmap_imported_memory(plane.memory);
    vulkan_device.free_imported_memory(plane.memory);
}
