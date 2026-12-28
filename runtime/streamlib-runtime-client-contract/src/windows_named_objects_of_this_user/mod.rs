// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Windows objects another program finds by name, opened by this user, SYSTEM and Administrators
//! alone. Each is found until its last handle closes, as a killed process's do; a view of shared
//! memory keeps the memory but not its name.

use std::ffi::OsStr;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
use windows_sys::Win32::System::Memory::{CreateFileMappingW, PAGE_READWRITE};
use windows_sys::Win32::System::Threading::CreateEventW;

use crate::windows_user::{
    MemoryWindowsAllocated, SecurityDescriptorOwnedByThisUser, nul_terminated_utf16,
    security_identifier_as_text, this_users_security_identifier,
};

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

/// `byte_count` bytes of memory shared as `name`, zeros where nothing was there already. Memory
/// another account made under the name is refused: Windows opens it whatever access was asked for
/// here, and that account reads what is written into it.
pub fn create_shared_memory_only_this_user_opens(
    name: &str,
    byte_count: u32,
) -> io::Result<NamedObjectOfThisUser> {
    let security_descriptor =
        SecurityDescriptorOwnedByThisUser::of_a_named_object_no_one_else_opens()?;
    let name = nul_terminated_utf16(OsStr::new(name));
    // SAFETY: the name is nul-terminated, the attributes and the descriptor they point at outlive
    // the call, and the invalid handle asks for memory no file backs.
    let memory = unsafe {
        made_or_found(CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            &security_descriptor.attributes(),
            PAGE_READWRITE,
            0,
            byte_count,
            name.as_ptr(),
        ))?
    };
    if memory.was_there_already {
        refuse_an_object_not_owned_by(this_users_security_identifier()?, &memory.handle)?;
    }
    Ok(memory)
}

/// Refuse the object `handle` unless `account`, a security identifier, owns it.
fn refuse_an_object_not_owned_by(account: &str, handle: &OwnedHandle) -> io::Result<()> {
    let mut owner: PSID = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the handle is open, `owner` receives a pointer into the descriptor, and `descriptor`
    // an allocation taken over below.
    let status = unsafe {
        GetSecurityInfo(
            handle.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    // SAFETY: the call above allocated it for this caller to free with `LocalFree`.
    let _descriptor = unsafe { MemoryWindowsAllocated::taking_over(descriptor) };
    // SAFETY: the owner's identifier lives in the descriptor, freed after this.
    let owner = unsafe { security_identifier_as_text(owner)? };
    if owner == account {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("the Windows account {owner} already made one of the same name"),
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
