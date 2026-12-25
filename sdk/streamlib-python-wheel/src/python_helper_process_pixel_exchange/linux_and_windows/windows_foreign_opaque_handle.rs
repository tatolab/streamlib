// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::windows::io::BorrowedHandle;

use pyo3::prelude::*;
use streamlib::sdk::rhi::{PixelFormat, PixelPlanesWithinOneAllocation};

use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;

/// What a foreign device states about the Vulkan buffer whose memory it
/// exported as an opaque NT handle: the handle answers nothing itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForeignVulkanBufferBehindAnOpaqueHandle {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixel_format: PixelFormat,
    pub(crate) allocation_byte_size: u64,
    pub(crate) memory_type_index: u32,
    pub(crate) plane_offsets_bytes: Vec<u64>,
    pub(crate) plane_strides_bytes: Vec<u64>,
}

impl HelperProcessGpuExchangeClient {
    /// Register the memory behind `foreign_memory` with the surface-share
    /// service, with the plane layout of the pixels inside it and the mark
    /// that a foreign device writes it, and return the surface id the service
    /// minted. The caller owes the registration its
    /// [`Self::unregister_foreign_surface`].
    pub(crate) fn register_a_foreign_vulkan_buffer(
        &self,
        foreign_memory: BorrowedHandle<'_>,
        buffer: &ForeignVulkanBufferBehindAnOpaqueHandle,
    ) -> PyResult<String> {
        let planes = PixelPlanesWithinOneAllocation::new(
            buffer.pixel_format,
            buffer.width,
            buffer.height,
            buffer.allocation_byte_size,
            buffer.plane_offsets_bytes.clone(),
            buffer.plane_strides_bytes.clone(),
            true,
        )
        .map_err(|refusal| {
            pyo3::exceptions::PyRuntimeError::new_err(format!(
                "the foreign Vulkan buffer's planes were refused: {refusal}"
            ))
        })?;
        let mut check_in_request = serde_json::json!({
            "op": "check_in",
            "runtime_id": self.foreign_surface_registration_runtime_id,
            "width": buffer.width,
            "height": buffer.height,
            "format": buffer.pixel_format.wire_name(),
            "resource_type": "pixel_buffer",
            "handle_type": "opaque_fd",
            "plane_sizes": [buffer.allocation_byte_size],
            "plane_offsets": [0u64],
            "plane_strides": [planes.plane_strides_bytes()[0]],
            "vk_memory_type_index": buffer.memory_type_index,
        });
        planes.write_surface_share_fields(&mut check_in_request);
        self.check_in_foreign_memory(
            &check_in_request,
            foreign_memory,
            "the foreign Vulkan buffer",
        )
    }
}
