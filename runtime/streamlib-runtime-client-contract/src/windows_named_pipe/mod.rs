// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The Windows named pipes a runtime serves, and how a client tells that its own user's runtime is
//! the one serving.

use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;

use windows_sys::Win32::Foundation::{ERROR_PIPE_BUSY, ERROR_SUCCESS, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{
    LookupAccountSidW, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    CreateNamedPipeW, GetNamedPipeServerProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, PeekNamedPipe,
};

use crate::windows_user::{
    MemoryWindowsAllocated, SecurityDescriptorOwnedByThisUser, nul_terminated_utf16,
    security_identifier_as_text, this_users_security_identifier,
};

/// The bytes Windows holds each way for a reader that has not taken them yet.
const NAMED_PIPE_BUFFER_BYTES: u32 = 64 * 1024;

/// Which instance of a named pipe is being created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedPipeInstance {
    /// The first, refused while any process has an instance of the same name.
    TheFirst,
    /// One more beside those already served, or left open by the clients of a server that ended.
    OneMore,
}

/// Create an instance of the named pipe `path` for overlapped use, which only this user, SYSTEM
/// and Administrators can open, and none of them from another machine.
pub fn create_a_named_pipe_only_this_user_opens(
    path: &Path,
    instance: NamedPipeInstance,
) -> io::Result<OwnedHandle> {
    create_a_named_pipe(
        path,
        instance,
        PIPE_UNLIMITED_INSTANCES,
        &SecurityDescriptorOwnedByThisUser::of_a_named_object_no_one_else_opens()?,
    )
}

/// Create the one instance of the named pipe `path` for overlapped use, which every account on
/// this machine may open to read.
pub(crate) fn create_the_only_instance_of_a_named_pipe_everyone_may_read(
    path: &Path,
) -> io::Result<OwnedHandle> {
    create_a_named_pipe(
        path,
        NamedPipeInstance::TheFirst,
        1,
        &SecurityDescriptorOwnedByThisUser::of_a_named_pipe_everyone_may_read()?,
    )
}

/// Sixteen hexadecimal digits that tell apart the pipes made for different folders: the FNV-1a hash
/// of the folder's path in UTF-8, exactly as `path` spells it.
pub(crate) fn name_fingerprint_of(path: &Path) -> String {
    format!(
        "{:016x}",
        crate::fnv1a_64::fnv1a_64(path.to_string_lossy().as_bytes())
    )
}

fn create_a_named_pipe(
    path: &Path,
    instance: NamedPipeInstance,
    most_instances: u32,
    security_descriptor: &SecurityDescriptorOwnedByThisUser,
) -> io::Result<OwnedHandle> {
    let first_instance_flag = match instance {
        NamedPipeInstance::TheFirst => FILE_FLAG_FIRST_PIPE_INSTANCE,
        NamedPipeInstance::OneMore => 0,
    };
    let path = nul_terminated_utf16(path.as_os_str());
    // SAFETY: the path is nul-terminated, and the attributes and the descriptor they point at
    // outlive the call.
    let handle = unsafe {
        CreateNamedPipeW(
            path.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | first_instance_flag,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            most_instances,
            NAMED_PIPE_BUFFER_BYTES,
            NAMED_PIPE_BUFFER_BYTES,
            0,
            &security_descriptor.attributes(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call above just opened this handle and nothing else holds it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Whether opening a named pipe failed with `open_failure` because every instance of it serves
/// another client.
pub fn every_instance_of_the_named_pipe_is_busy(open_failure: &io::Error) -> bool {
    open_failure.raw_os_error() == Some(ERROR_PIPE_BUSY as i32)
}

/// Whether the other end of `pipe` is closed and none of its bytes are left to read.
pub fn is_the_named_pipe_closed_and_drained(pipe: &impl AsRawHandle) -> bool {
    // SAFETY: the handle is an open pipe, and every out-pointer may be null.
    let peeked = unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    peeked == 0
}

/// Refuse the pipe `connected_client` is connected to unless this process's own user owns it.
///
/// Any account can serve a pipe under a runtime's name while no runtime does, so a client calls
/// this before it writes anything.
pub fn refuse_a_named_pipe_another_user_owns(
    connected_client: &impl AsRawHandle,
) -> io::Result<()> {
    refuse_an_owner_other_than(
        this_users_security_identifier()?,
        &owner_of_the_named_pipe(connected_client)?,
    )
}

fn refuse_an_owner_other_than(
    this_users_security_identifier: &str,
    owner: &NamedPipeOwner,
) -> io::Result<()> {
    if owner.security_identifier == this_users_security_identifier {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "it is served by another user, {}",
            owner
                .account_name
                .as_deref()
                .unwrap_or(&owner.security_identifier)
        ),
    ))
}

/// The process serving the pipe `connected_client` is connected to, as Windows names it.
pub(crate) fn process_id_serving_the_named_pipe(connected_client: &File) -> io::Result<u32> {
    let mut process_id = 0u32;
    // SAFETY: the handle is an open pipe client, and the out-pointer is to a live local.
    if unsafe { GetNamedPipeServerProcessId(connected_client.as_raw_handle(), &mut process_id) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(process_id)
}

/// The account that owns a named pipe.
pub(crate) struct NamedPipeOwner {
    pub(crate) security_identifier: String,
    /// The account's name, when this machine can look it up.
    pub(crate) account_name: Option<String>,
}

/// Who owns the pipe `connected_client` is connected to. Windows lets a process name no owner but
/// its own user or a group it belongs to.
pub(crate) fn owner_of_the_named_pipe(
    connected_client: &impl AsRawHandle,
) -> io::Result<NamedPipeOwner> {
    let mut owner: PSID = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the handle is an open pipe client; `owner` receives a pointer into `descriptor`,
    // which receives an allocation taken over below.
    let status = unsafe {
        GetSecurityInfo(
            connected_client.as_raw_handle(),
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
    if owner.is_null() {
        return Err(io::Error::other("the named pipe names no owner"));
    }
    // SAFETY: `owner` points at the identifier inside the descriptor, which is still held.
    unsafe {
        Ok(NamedPipeOwner {
            security_identifier: security_identifier_as_text(owner)?,
            account_name: account_name_of(owner),
        })
    }
}

/// The name of the account `security_identifier` names, without its domain.
///
/// # Safety
///
/// `security_identifier` points at a valid security identifier.
unsafe fn account_name_of(security_identifier: PSID) -> Option<String> {
    /// `DNLEN` and `UNLEN` of `lmcons.h`, the longest a name Windows holds, fit well inside.
    const LONGEST_NAME_UNITS: usize = 512;
    let mut name = [0u16; LONGEST_NAME_UNITS];
    let mut name_units = name.len() as u32;
    let mut domain = [0u16; LONGEST_NAME_UNITS];
    let mut domain_units = domain.len() as u32;
    let mut kind_of_account = 0;
    // SAFETY: the caller vouches for the identifier, and every other pointer is to a live local of
    // the size passed.
    let looked_up = unsafe {
        LookupAccountSidW(
            std::ptr::null(),
            security_identifier,
            name.as_mut_ptr(),
            &mut name_units,
            domain.as_mut_ptr(),
            &mut domain_units,
            &mut kind_of_account,
        )
    };
    if looked_up == 0 {
        return None;
    }
    String::from_utf16(name.get(..name_units as usize)?).ok()
}

#[cfg(test)]
mod tests;
