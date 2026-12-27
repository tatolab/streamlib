// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An engine pixel buffer a test publishes for an encoder to check out.

use std::sync::Arc;

use streamlib::sdk::context::SurfaceStore;
use streamlib::sdk::engine::HostSurfaceStoreExt as _;
use streamlib::sdk::engine::host_rhi::{HostVulkanBuffer, HostVulkanDevice};
use streamlib::sdk::rhi::{PixelBuffer, PixelFormat};

const BYTES_PER_RGBA_PIXEL: u32 = 4;

/// Publish a new RGBA8 pixel buffer of this size in `slot`.
pub(crate) fn publish_an_rgba_pixel_buffer(
    producer: &SurfaceStore,
    host_device: &Arc<HostVulkanDevice>,
    slot: &str,
    width: u32,
    height: u32,
) {
    let exported = HostVulkanBuffer::new_exported_as_an_opaque_handle(
        host_device,
        u64::from(width) * u64::from(height) * u64::from(BYTES_PER_RGBA_PIXEL),
    )
    .expect("a buffer another process may import");
    let pixel_buffer = PixelBuffer::from_host_vulkan_buffer(
        Arc::new(exported),
        width,
        height,
        BYTES_PER_RGBA_PIXEL,
        PixelFormat::Rgba32,
    );
    producer
        .register_pixel_buffer_with_timeline(slot, &pixel_buffer, None, None)
        .expect("the pixel buffer is published");
}
