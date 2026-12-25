// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The engine-allocated render-target image an in-process adapter test wraps.

use streamlib::sdk::context::GpuContext;
use streamlib::sdk::error::Error;
use streamlib::sdk::rhi::{Texture, TextureFormat};

/// A DMA-BUF image on Linux, an image over a private IOSurface on macOS, an
/// opaque-handle one on Windows.
pub(crate) fn acquire_render_target_texture(
    gpu: &GpuContext,
    width: u32,
    height: u32,
    format: TextureFormat,
) -> Result<Texture, Error> {
    #[cfg(target_os = "linux")]
    return gpu.acquire_render_target_dma_buf_image(width, height, format);
    #[cfg(target_os = "macos")]
    return gpu.acquire_render_target_iosurface_image(width, height, format);
    #[cfg(target_os = "windows")]
    {
        use streamlib::sdk::engine::host_rhi::HostVulkanTexture;
        use streamlib::sdk::engine::{HostGpuDeviceExt as _, HostTextureExt as _};
        use streamlib::sdk::rhi::{TextureDescriptor, TextureUsages};

        HostVulkanTexture::new_exported_as_an_opaque_handle(
            gpu.device().vulkan_device(),
            &TextureDescriptor::new(width, height, format)
                .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING),
        )
        .map(Texture::from_vulkan)
    }
}
