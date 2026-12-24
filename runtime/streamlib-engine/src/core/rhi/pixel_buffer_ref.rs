// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Platform pixel buffer reference.

use super::PixelFormat;

/// Platform pixel buffer reference.
///
/// Holds an `Arc<HostVulkanBuffer>` — the role-agnostic bottom-layer
/// primitive, which carries no pixel shape — plus the pixel-shaped metadata
/// this reference adds: width, height, format, bytes-per-pixel.
///
/// Clone bumps the Arc's refcount; no image data is ever copied.
#[derive(Clone)]
pub struct PixelBufferRef {
    pub(crate) inner: std::sync::Arc<crate::vulkan::rhi::HostVulkanBuffer>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) bytes_per_pixel: u32,
    pub(crate) format: PixelFormat,
}

impl PixelBufferRef {
    /// Query the pixel format.
    pub fn format(&self) -> PixelFormat {
        self.format
    }

    /// Query the width.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Query the height.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Bytes per pixel.
    pub fn bytes_per_pixel(&self) -> u32 {
        self.bytes_per_pixel
    }

    pub fn plane_count(&self) -> u32 {
        self.inner.plane_count()
    }

    /// Mapped base address for `plane_index`, or null if the plane index
    /// is out of range or the backend doesn't expose CPU-mapped planes.
    pub fn plane_base_address(&self, plane_index: u32) -> *mut u8 {
        self.inner.plane_mapped_ptr(plane_index)
    }

    /// Byte size of `plane_index`, or `0` if the plane index is out of
    /// range.
    pub fn plane_size(&self, plane_index: u32) -> u64 {
        self.inner.plane_size(plane_index)
    }
}

impl std::fmt::Debug for PixelBufferRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PixelBufferRef")
            .field("format", &self.format())
            .field("width", &self.width())
            .field("height", &self.height())
            .finish()
    }
}
