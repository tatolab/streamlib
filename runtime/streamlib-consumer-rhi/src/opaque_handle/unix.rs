// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::fd::{AsRawFd as _, FromRawFd as _, IntoRawFd as _, OwnedFd};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia::vk::{
    KhrExternalMemoryFdExtensionDeviceCommands as _,
    KhrExternalSemaphoreFdExtensionDeviceCommands as _,
};

/// An opaque handle this process holds.
pub type OwnedOpaqueHandle = OwnedFd;

/// What an exported object keeps between exports: nothing, since each export mints a file
/// descriptor of its own.
#[derive(Debug, Default)]
pub struct OpaqueHandleKeptBetweenExports;

/// The type an opaque handle to memory is exported and imported as.
pub const OPAQUE_MEMORY_HANDLE_TYPE: vk::ExternalMemoryHandleTypeFlags =
    vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;

/// The type an opaque handle to a semaphore is exported and imported as.
pub const OPAQUE_SEMAPHORE_HANDLE_TYPE: vk::ExternalSemaphoreHandleTypeFlags =
    vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_FD;

/// The device extension that exports and imports an opaque handle to memory.
pub const OPAQUE_HANDLE_MEMORY_EXTENSION: vk::Extension = vk::KHR_EXTERNAL_MEMORY_FD_EXTENSION;

/// The device extension that exports and imports an opaque handle to a semaphore.
pub const OPAQUE_HANDLE_SEMAPHORE_EXTENSION: vk::Extension =
    vk::KHR_EXTERNAL_SEMAPHORE_FD_EXTENSION;

/// A new opaque handle to `memory`.
///
/// # Safety
///
/// `device` made `memory` exportable as [`OPAQUE_MEMORY_HANDLE_TYPE`] and enabled
/// [`OPAQUE_HANDLE_MEMORY_EXTENSION`], and every export of `memory` is given the same
/// [`OpaqueHandleKeptBetweenExports`].
pub unsafe fn export_an_opaque_handle_to_memory(
    device: &Device,
    memory: vk::DeviceMemory,
    _kept_between_exports: &OpaqueHandleKeptBetweenExports,
) -> Result<OwnedOpaqueHandle, vk::ErrorCode> {
    let info = vk::MemoryGetFdInfoKHR::builder()
        .memory(memory)
        .handle_type(OPAQUE_MEMORY_HANDLE_TYPE);
    // SAFETY: the caller's; a file descriptor the driver returns is the caller's to close.
    unsafe { Ok(OwnedFd::from_raw_fd(device.get_memory_fd_khr(&info)?)) }
}

/// A new opaque handle to `semaphore`.
///
/// # Safety
///
/// `device` made `semaphore` exportable as [`OPAQUE_SEMAPHORE_HANDLE_TYPE`] and enabled
/// [`OPAQUE_HANDLE_SEMAPHORE_EXTENSION`], and every export of `semaphore` is given the same
/// [`OpaqueHandleKeptBetweenExports`].
pub unsafe fn export_an_opaque_handle_to_a_semaphore(
    device: &Device,
    semaphore: vk::Semaphore,
    _kept_between_exports: &OpaqueHandleKeptBetweenExports,
) -> Result<OwnedOpaqueHandle, vk::ErrorCode> {
    let info = vk::SemaphoreGetFdInfoKHR::builder()
        .semaphore(semaphore)
        .handle_type(OPAQUE_SEMAPHORE_HANDLE_TYPE);
    // SAFETY: the caller's; a file descriptor the driver returns is the caller's to close.
    unsafe { Ok(OwnedFd::from_raw_fd(device.get_semaphore_fd_khr(&info)?)) }
}

/// Allocate `allocate_info` as the memory `opaque_handle` names.
///
/// The file descriptor is the driver's from this call on, whatever the call answers: the
/// specification leaves a refused one with the caller, but a driver that closes it anyway, as
/// NVIDIA does a DMA-BUF, would make a close here land on whatever has since been given its number.
///
/// # Safety
///
/// `allocate_info` states the exporter's size and memory type, and `device` enabled
/// [`OPAQUE_HANDLE_MEMORY_EXTENSION`].
pub unsafe fn allocate_memory_importing_an_opaque_handle(
    device: &Device,
    opaque_handle: OwnedOpaqueHandle,
    allocate_info: vk::MemoryAllocateInfoBuilder<'_>,
) -> Result<vk::DeviceMemory, vk::ErrorCode> {
    let mut import_info = vk::ImportMemoryFdInfoKHR::builder()
        .handle_type(OPAQUE_MEMORY_HANDLE_TYPE)
        .fd(opaque_handle.into_raw_fd());
    // SAFETY: the caller's; the chained struct outlives the call.
    unsafe { device.allocate_memory(&allocate_info.push_next(&mut import_info), None) }
}

/// Replace what `semaphore` holds with the semaphore `opaque_handle` names, for good.
///
/// # Safety
///
/// `semaphore` is `device`'s, of the exported semaphore's type and in no pending submission, and
/// `device` enabled [`OPAQUE_HANDLE_SEMAPHORE_EXTENSION`].
pub unsafe fn import_an_opaque_handle_into_a_semaphore(
    device: &Device,
    semaphore: vk::Semaphore,
    opaque_handle: OwnedOpaqueHandle,
) -> Result<(), vk::ErrorCode> {
    let info = vk::ImportSemaphoreFdInfoKHR::builder()
        .semaphore(semaphore)
        .handle_type(OPAQUE_SEMAPHORE_HANDLE_TYPE)
        .fd(opaque_handle.as_raw_fd());
    // SAFETY: the caller's.
    unsafe { device.import_semaphore_fd_khr(&info) }?;
    // The driver owns the file descriptor of a semaphore it imported.
    let _ = opaque_handle.into_raw_fd();
    Ok(())
}
