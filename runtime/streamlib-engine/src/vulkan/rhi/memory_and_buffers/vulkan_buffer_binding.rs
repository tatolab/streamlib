// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one trait every buffer the RHI records or binds goes through:
//! [`PixelBuffer`], [`Buffer`], or a raw [`HostVulkanBuffer`] — the last for
//! allocation flavors with no wrapper above it, such as the OPAQUE_FD
//! buffers CUDA interop exports.
//!
//! Transfer and barrier recording read the `(vk::Buffer, vk::DeviceSize)`
//! pair only. A kernel binding site also checks the buffer's usages through
//! [`VulkanBufferLike::vk_buffer_bound_as`], so a buffer allocated without a
//! role is refused in that role by name, before anything records.
//!
//! [`PixelBuffer`]: crate::core::rhi::PixelBuffer
//! [`Buffer`]: crate::core::rhi::Buffer
//! [`HostVulkanBuffer`]: crate::vulkan::rhi::HostVulkanBuffer

use vulkanalia::vk;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::rhi::Buffer;
use crate::core::rhi::{BufferUsages, PixelBuffer};
use crate::core::{Error, Result};

/// Any buffer the RHI records or binds, projected onto the raw
/// `(vk::Buffer, vk::DeviceSize)` pair and the usages it was created for.
pub trait VulkanBufferLike {
    fn vk_buffer(&self) -> vk::Buffer;
    fn vk_buffer_size(&self) -> vk::DeviceSize;
    fn buffer_usages(&self) -> BufferUsages;

    /// The buffer's handle and size for a binding in `role`, or a refusal
    /// naming the binding site when the buffer was not created for `role`.
    /// `binding_site` runs only for the refusal, so a bind on a per-frame path
    /// formats nothing.
    fn vk_buffer_bound_as(
        &self,
        role: BufferUsages,
        binding_site: impl FnOnce() -> String,
    ) -> Result<(vk::Buffer, vk::DeviceSize)> {
        let usages = self.buffer_usages();
        if !usages.contains(role) {
            return Err(Error::Configuration(format!(
                "{}: the buffer bound as {role} was created for {usages} only",
                binding_site()
            )));
        }
        Ok((self.vk_buffer(), self.vk_buffer_size()))
    }
}

impl VulkanBufferLike for PixelBuffer {
    fn vk_buffer(&self) -> vk::Buffer {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.buffer_ref().inner.buffer()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            vk::Buffer::null()
        }
    }

    fn vk_buffer_size(&self) -> vk::DeviceSize {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.buffer_ref().inner.size()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            0
        }
    }

    fn buffer_usages(&self) -> BufferUsages {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.buffer_ref().inner.buffer_usages()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            BufferUsages::NONE
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl VulkanBufferLike for Buffer {
    fn vk_buffer(&self) -> vk::Buffer {
        self.host_inner().buffer()
    }
    fn vk_buffer_size(&self) -> vk::DeviceSize {
        self.host_inner().size()
    }
    fn buffer_usages(&self) -> BufferUsages {
        self.host_inner().buffer_usages()
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl VulkanBufferLike for crate::vulkan::rhi::HostVulkanBuffer {
    fn vk_buffer(&self) -> vk::Buffer {
        self.buffer()
    }
    fn vk_buffer_size(&self) -> vk::DeviceSize {
        self.size()
    }
    fn buffer_usages(&self) -> BufferUsages {
        // The inherent accessor, which method resolution prefers over this one.
        crate::vulkan::rhi::HostVulkanBuffer::buffer_usages(self)
    }
}
