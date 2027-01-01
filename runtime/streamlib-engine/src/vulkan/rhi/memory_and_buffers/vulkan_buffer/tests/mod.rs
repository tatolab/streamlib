// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The Vulkan buffer's tests, split by concern, and the imports they share.

use super::*;

use vulkanalia::vk;

use crate::core::Error;

use crate::vulkan::rhi::HostVulkanDevice;

mod batches_and_rewrites_of_a_buffer_tests;
mod device_local_geometry_buffer_tests;
#[cfg(target_os = "linux")]
mod dma_buf_export_and_fd_refusal_tests;
#[cfg(target_os = "linux")]
mod dma_buf_import_tests;
mod host_visible_and_storage_buffer_tests;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod opaque_handle_export_tests;
