// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The handle to a surface's `produce_done` timeline that other processes are given on Windows.

use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};

use streamlib_surface_client::OwnedSurfaceShareHandle;
use windows_sys::Win32::Foundation::{DuplicateHandle, GENERIC_READ};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// A handle to `produce_done` that waits on the timeline but cannot signal it.
///
/// NVIDIA's Windows driver moves a timeline to `u64::MAX`, in every process and for good, when a
/// process that could signal it ends without destroying its import. Every later write would then
/// look done to its readers. `GENERIC_READ` leaves out the right to signal and keeps those the
/// driver asks for to import the timeline and wait on it.
pub(super) fn a_produce_done_handle_that_only_waits(
    produce_done: &OwnedSurfaceShareHandle,
) -> std::io::Result<OwnedSurfaceShareHandle> {
    let mut only_waits = std::ptr::null_mut();
    // SAFETY: `produce_done` is open in this process, which both process handles name, and the
    // out-pointer is to a live local.
    let duplicated = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            produce_done.as_raw_handle(),
            GetCurrentProcess(),
            &mut only_waits,
            GENERIC_READ,
            0,
            0,
        )
    };
    if duplicated == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the call above just opened this handle and nothing else holds it.
    Ok(unsafe { OwnedHandle::from_raw_handle(only_waits) })
}

#[cfg(test)]
mod tests;
