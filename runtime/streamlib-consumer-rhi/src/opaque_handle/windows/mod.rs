// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::sync::{Mutex, PoisonError};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia::vk::{
    KhrExternalMemoryWin32ExtensionDeviceCommands as _,
    KhrExternalSemaphoreWin32ExtensionDeviceCommands as _,
};

/// An opaque handle this process holds.
pub type OwnedOpaqueHandle = OwnedHandle;

/// The handle an exported object keeps, which every export duplicates: the driver may be asked for an
/// object's NT handle only once (VUID-VkMemoryGetWin32HandleInfoKHR-handleType-00663 and
/// VUID-VkSemaphoreGetWin32HandleInfoKHR-handleType-01127). It holds a reference to the object's
/// payload, so it lives as long as the object does.
#[derive(Debug, Default)]
pub struct OpaqueHandleKeptBetweenExports(Mutex<Option<OwnedHandle>>);

impl OpaqueHandleKeptBetweenExports {
    fn duplicated_or_first_asked_of_the_driver(
        &self,
        ask_the_driver: impl FnOnce() -> Result<vk::HANDLE, vk::ErrorCode>,
    ) -> Result<OwnedOpaqueHandle, vk::ErrorCode> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = match &mut *kept {
            Some(kept) => kept,
            // SAFETY: an NT handle the driver returns is the caller's to close.
            unasked => unasked.insert(unsafe { OwnedHandle::from_raw_handle(ask_the_driver()?) }),
        };
        kept.try_clone().map_err(|refusal| {
            tracing::warn!("an exported object's kept NT handle did not duplicate: {refusal}");
            vk::ErrorCode::TOO_MANY_OBJECTS
        })
    }
}

/// The type an opaque handle to memory is exported and imported as.
pub const OPAQUE_MEMORY_HANDLE_TYPE: vk::ExternalMemoryHandleTypeFlags =
    vk::ExternalMemoryHandleTypeFlags::OPAQUE_WIN32;

/// The type an opaque handle to a semaphore is exported and imported as.
pub const OPAQUE_SEMAPHORE_HANDLE_TYPE: vk::ExternalSemaphoreHandleTypeFlags =
    vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_WIN32;

/// The device extension that exports and imports an opaque handle to memory.
pub const OPAQUE_HANDLE_MEMORY_EXTENSION: vk::Extension = vk::KHR_EXTERNAL_MEMORY_WIN32_EXTENSION;

/// The device extension that exports and imports an opaque handle to a semaphore.
pub const OPAQUE_HANDLE_SEMAPHORE_EXTENSION: vk::Extension =
    vk::KHR_EXTERNAL_SEMAPHORE_WIN32_EXTENSION;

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
    kept_between_exports: &OpaqueHandleKeptBetweenExports,
) -> Result<OwnedOpaqueHandle, vk::ErrorCode> {
    let info = vk::MemoryGetWin32HandleInfoKHR::builder()
        .memory(memory)
        .handle_type(OPAQUE_MEMORY_HANDLE_TYPE);
    // SAFETY: the caller's.
    kept_between_exports.duplicated_or_first_asked_of_the_driver(|| unsafe {
        device.get_memory_win32_handle_khr(&info)
    })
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
    kept_between_exports: &OpaqueHandleKeptBetweenExports,
) -> Result<OwnedOpaqueHandle, vk::ErrorCode> {
    let info = vk::SemaphoreGetWin32HandleInfoKHR::builder()
        .semaphore(semaphore)
        .handle_type(OPAQUE_SEMAPHORE_HANDLE_TYPE);
    // SAFETY: the caller's.
    kept_between_exports.duplicated_or_first_asked_of_the_driver(|| unsafe {
        device.get_semaphore_win32_handle_khr(&info)
    })
}

/// Allocate `allocate_info` as the memory `opaque_handle` names. The memory holds a reference of its
/// own, so the handle closes here.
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
    let mut import_info = vk::ImportMemoryWin32HandleInfoKHR::builder()
        .handle_type(OPAQUE_MEMORY_HANDLE_TYPE)
        .handle(opaque_handle.as_raw_handle());
    // SAFETY: the caller's; the chained struct outlives the call.
    unsafe { device.allocate_memory(&allocate_info.push_next(&mut import_info), None) }
}

/// Replace what `semaphore` holds with the semaphore `opaque_handle` names, for good. The
/// semaphore holds a reference of its own, so the handle closes here.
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
    let info = vk::ImportSemaphoreWin32HandleInfoKHR::builder()
        .semaphore(semaphore)
        .handle_type(OPAQUE_SEMAPHORE_HANDLE_TYPE)
        .handle(opaque_handle.as_raw_handle());
    // SAFETY: the caller's.
    unsafe { device.import_semaphore_win32_handle_khr(&info) }
}

#[cfg(test)]
mod tests;
