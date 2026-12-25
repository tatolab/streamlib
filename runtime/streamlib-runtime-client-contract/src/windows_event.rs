// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Windows events: objects a thread waits on until another signals them.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};

/// An unnamed event no child inherits, which once signaled stays so until it is reset.
pub fn create_an_event_signaled_until_reset() -> io::Result<OwnedHandle> {
    const STAYS_SIGNALED_UNTIL_RESET: i32 = 1;
    const NOT_SIGNALED_AT_FIRST: i32 = 0;
    // SAFETY: both pointers may be null, for the default security and no name.
    let event = unsafe {
        CreateEventW(
            std::ptr::null(),
            STAYS_SIGNALED_UNTIL_RESET,
            NOT_SIGNALED_AT_FIRST,
            std::ptr::null(),
        )
    };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle was just opened, and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(event) })
}

/// Signal `event`, waking every thread waiting on it.
pub fn signal_the_event(event: &OwnedHandle) -> io::Result<()> {
    // SAFETY: the handle is open for the call.
    if unsafe { SetEvent(event.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Leave `event` not signaled until it is signaled again.
pub fn reset_the_event(event: &OwnedHandle) -> io::Result<()> {
    // SAFETY: the handle is open for the call.
    if unsafe { ResetEvent(event.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
