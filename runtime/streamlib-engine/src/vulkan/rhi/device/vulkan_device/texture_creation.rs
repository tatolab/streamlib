// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use crate::core::Result;
use crate::core::rhi::TextureDescriptor;
use crate::vulkan::rhi::HostVulkanTexture;

use super::HostVulkanDevice;

impl HostVulkanDevice {
    /// Create a texture on this device.
    pub fn create_texture(self: &Arc<Self>, desc: &TextureDescriptor) -> Result<HostVulkanTexture> {
        HostVulkanTexture::new(self, desc)
    }

    /// Create a non-exportable device-local texture for same-process consumers.
    ///
    /// Unlike [`create_texture`], this skips the DMA-BUF export pool and
    /// allocates from the default VMA pool. Use this for textures that never
    /// cross process boundaries — NVIDIA Linux caps DMA-BUF exportable
    /// allocations after swapchain creation, so minimizing exportable
    /// allocations is important.
    pub fn create_texture_local(
        self: &Arc<Self>,
        desc: &TextureDescriptor,
    ) -> Result<HostVulkanTexture> {
        HostVulkanTexture::new_device_local(self, desc)
    }

    /// Create an OPAQUE_FD-exportable texture whose memory a foreign device
    /// (a helper child's Vulkan import, CUDA) can adopt whole.
    ///
    /// Thin wrapper over [`HostVulkanTexture::new_exported_as_an_opaque_handle`]; that
    /// constructor's usage and format rules apply.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub fn create_texture_exported_as_an_opaque_handle(
        self: &Arc<Self>,
        desc: &TextureDescriptor,
    ) -> Result<HostVulkanTexture> {
        HostVulkanTexture::new_exported_as_an_opaque_handle(self, desc)
    }
}
