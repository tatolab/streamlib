// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Windows objects another program finds by name, opened by this user, SYSTEM and Administrators
//! alone. Each is found until its last handle closes, as a killed process's do; a view of shared
//! memory keeps the memory but not its name.

use std::ffi::OsStr;
use std::io;
use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Memory::{CreateFileMappingW, PAGE_READWRITE};
use windows_sys::Win32::System::Threading::CreateEventW;

use crate::windows_user::{SecurityDescriptorOwnedByThisUser, nul_terminated_utf16};

/// An object made, or found there already.
#[derive(Debug)]
pub struct NamedObjectOfThisUser {
    pub handle: OwnedHandle,
    /// Another holder made it first, so it is as that one left it.
    pub was_there_already: bool,
}

/// The event `name`, for its existence alone: it is never signaled.
pub fn create_an_event_only_this_user_opens(name: &str) -> io::Result<NamedObjectOfThisUser> {
    const STAYS_SIGNALED_UNTIL_RESET: i32 = 1;
    const NOT_SIGNALED_AT_FIRST: i32 = 0;
    let security_descriptor =
        SecurityDescriptorOwnedByThisUser::of_a_named_object_no_one_else_opens()?;
    let name = nul_terminated_utf16(OsStr::new(name));
    // SAFETY: the name is nul-terminated, and the attributes and the descriptor they point at
    // outlive the call.
    unsafe {
        made_or_found(CreateEventW(
            &security_descriptor.attributes(),
            STAYS_SIGNALED_UNTIL_RESET,
            NOT_SIGNALED_AT_FIRST,
            name.as_ptr(),
        ))
    }
}

/// `byte_count` bytes of memory shared as `name`, zeros where nothing was there already.
pub fn create_shared_memory_only_this_user_opens(
    name: &str,
    byte_count: u32,
) -> io::Result<NamedObjectOfThisUser> {
    let security_descriptor =
        SecurityDescriptorOwnedByThisUser::of_a_named_object_no_one_else_opens()?;
    let name = nul_terminated_utf16(OsStr::new(name));
    // SAFETY: the name is nul-terminated, the attributes and the descriptor they point at outlive
    // the call, and the invalid handle asks for memory no file backs.
    unsafe {
        made_or_found(CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            &security_descriptor.attributes(),
            PAGE_READWRITE,
            0,
            byte_count,
            name.as_ptr(),
        ))
    }
}

/// The object a create call answered with `handle`.
///
/// # Safety
///
/// `handle` is the answer of a create call this thread just made, and nothing else owns it.
unsafe fn made_or_found(handle: RawHandle) -> io::Result<NamedObjectOfThisUser> {
    // SAFETY: reads this thread's last error.
    let last_error = unsafe { GetLastError() };
    if handle.is_null() {
        return Err(io::Error::from_raw_os_error(last_error as i32));
    }
    Ok(NamedObjectOfThisUser {
        // SAFETY: the caller vouches for the handle.
        handle: unsafe { OwnedHandle::from_raw_handle(handle) },
        was_there_already: last_error == ERROR_ALREADY_EXISTS,
    })
}

#[cfg(test)]
mod tests;
