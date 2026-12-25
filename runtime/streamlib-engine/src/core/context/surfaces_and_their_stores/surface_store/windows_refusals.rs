// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Surface sharing between processes on Windows, refused by name: a GPU frame
//! stays in the process that made it.

use crate::core::rhi::{PixelBuffer, TensorStorageBufferLayout, Texture};
use crate::core::{Error, Result};

use super::SurfaceStoreInner;

fn refused<Shared>(operation: &str) -> Result<Shared> {
    Err(Error::NotSupported(format!(
        "SurfaceStore::{operation}: sharing a GPU frame with another process is not supported on \
         Windows yet"
    )))
}

impl SurfaceStoreInner {
    pub(super) fn connect(&self) -> Result<()> {
        refused("connect")
    }

    pub(super) fn check_in(&self, _pixel_buffer: &PixelBuffer) -> Result<String> {
        refused("check_in")
    }

    pub(super) fn check_out(&self, _surface_id: &str) -> Result<PixelBuffer> {
        refused("check_out")
    }

    pub(super) fn register_buffer(
        &self,
        _pool_id: &str,
        _pixel_buffer: &PixelBuffer,
    ) -> Result<()> {
        refused("register_buffer")
    }

    pub(super) fn lookup_buffer(&self, _pool_id: &str) -> Result<PixelBuffer> {
        refused("lookup_buffer")
    }

    pub(super) fn register_storage_buffer(
        &self,
        _surface_id: &str,
        _buffer: &crate::core::rhi::Buffer,
        _tensor_layout: &TensorStorageBufferLayout,
    ) -> Result<()> {
        refused("register_storage_buffer")
    }

    pub(super) fn lookup_texture(
        &self,
        _surface_id: &str,
    ) -> Result<(Texture, streamlib_consumer_rhi::VulkanLayout)> {
        refused("lookup_texture")
    }

    pub(super) fn update_image_layout(
        &self,
        _surface_id: &str,
        _layout: streamlib_consumer_rhi::VulkanLayout,
    ) -> Result<()> {
        refused("update_image_layout")
    }
}
