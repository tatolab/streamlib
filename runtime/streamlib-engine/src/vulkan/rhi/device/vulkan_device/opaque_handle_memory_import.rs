// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_consumer_rhi::opaque_handle::{
    OPAQUE_HANDLE_MEMORY_EXTENSION, OwnedOpaqueHandle, allocate_memory_importing_an_opaque_handle,
};
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::{Error, Result};

use super::HostVulkanDevice;

impl HostVulkanDevice {
    /// Import an opaque handle as device memory at the memory type index the
    /// exporter allocated from: an opaque handle has no properties query, so
    /// the exporter's stated index is the only conforming one.
    ///
    /// The handle is consumed whatever the outcome; see
    /// [`allocate_memory_importing_an_opaque_handle`].
    pub fn import_opaque_handle_memory_at_stated_memory_type_index(
        &self,
        opaque_handle: OwnedOpaqueHandle,
        allocation_size: vk::DeviceSize,
        stated_memory_type_index: u32,
    ) -> Result<vk::DeviceMemory> {
        if !self.supports_external_memory {
            return Err(Error::NotSupported(format!(
                "opaque handle import: {} did not enable {}",
                self.device_name, OPAQUE_HANDLE_MEMORY_EXTENSION.name
            )));
        }
        if stated_memory_type_index >= self.memory_properties.memory_type_count {
            return Err(Error::Configuration(format!(
                "opaque handle import: the stated memory type index {stated_memory_type_index} is not \
                 one of the {} memory types {} has",
                self.memory_properties.memory_type_count, self.device_name
            )));
        }

        let allocate_info = vk::MemoryAllocateInfo::builder()
            .allocation_size(allocation_size)
            .memory_type_index(stated_memory_type_index);
        // SAFETY: the extension is enabled, and the caller states the exporter's size and type.
        let memory = unsafe {
            allocate_memory_importing_an_opaque_handle(&self.device, opaque_handle, allocate_info)
        }
        .map_err(|e| {
            Error::GpuError(format!(
                "opaque handle import of {allocation_size} bytes at memory type \
                     {stated_memory_type_index} on {} failed: {e}",
                self.device_name
            ))
        })?;
        let count = self.count_one_more_live_raw_allocation();
        tracing::debug!(
            allocation_size,
            stated_memory_type_index,
            live = count,
            "HostVulkanDevice: opaque-handle memory imported"
        );
        Ok(memory)
    }
}
