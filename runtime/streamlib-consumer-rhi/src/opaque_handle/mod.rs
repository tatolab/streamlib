// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Vulkan's opaque handle to GPU memory or a timeline semaphore, which another process imports on
//! the same GPU: a file descriptor (`OPAQUE_FD`) on Unix and an NT handle (`OPAQUE_WIN32`) on
//! Windows.
//!
//! An [`OwnedOpaqueHandle`] is closed when it drops. An import takes it by value, so its caller holds
//! nothing afterwards.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use vulkanalia::vk;

#[cfg(unix)]
use unix as of_this_platform;
#[cfg(windows)]
use windows as of_this_platform;

pub use of_this_platform::{
    OPAQUE_HANDLE_MEMORY_EXTENSION, OPAQUE_HANDLE_SEMAPHORE_EXTENSION, OPAQUE_MEMORY_HANDLE_TYPE,
    OPAQUE_SEMAPHORE_HANDLE_TYPE, OpaqueHandleKeptBetweenExports, OwnedOpaqueHandle,
    allocate_memory_importing_an_opaque_handle, export_an_opaque_handle_to_a_semaphore,
    export_an_opaque_handle_to_memory, import_an_opaque_handle_into_a_semaphore,
};

/// The usage of every buffer whose memory crosses behind an opaque handle: Vulkan binds the memory
/// only to a buffer made with the usage of the one it was exported from.
pub const OPAQUE_HANDLE_BUFFER_USAGE: vk::BufferUsageFlags =
    vk::BufferUsageFlags::from_bits_truncate(
        vk::BufferUsageFlags::TRANSFER_SRC.bits()
            | vk::BufferUsageFlags::TRANSFER_DST.bits()
            | vk::BufferUsageFlags::STORAGE_BUFFER.bits(),
    );
