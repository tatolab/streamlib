// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The Windows named pipes a runtime serves, and how the local API's pipe carries the end of its
//! client's input.

use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{
    LookupAccountSidW, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    CreateNamedPipeW, GetNamedPipeServerProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

use crate::windows_user::{
    MemoryWindowsAllocated, SecurityDescriptorOwnedByThisUser, nul_terminated_utf16,
    security_identifier_as_text,
};

/// How many writes of no bytes in a row end a client's input on the local API's named pipe.
///
/// A named pipe has no half-close. One empty write alone ends nothing, because Node.js makes one
/// at the end of an HTTP request.
pub const EMPTY_WRITES_THAT_END_A_LOCAL_API_CLIENTS_INPUT: usize = 2;

/// What opening a named pipe answers while every instance of it serves another client.
pub const ERROR_EVERY_NAMED_PIPE_INSTANCE_IS_BUSY: i32 =
    windows_sys::Win32::Foundation::ERROR_PIPE_BUSY as i32;

/// The bytes Windows holds each way for a reader that has not taken them yet.
const NAMED_PIPE_BUFFER_BYTES: u32 = 64 * 1024;

/// Which instance of a named pipe is being created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedPipeInstance {
    /// The first, refused while any process has an instance of the same name.
    TheFirst,
    /// One more beside those this process already serves.
    OneMore,
}

/// Create an instance of the named pipe `path` for overlapped use, which only this user, SYSTEM
/// and Administrators can open, and none of them from another machine.
///
/// Its bytes are read as a stream, and it is a message pipe so a write of no bytes reaches the
/// reader.
pub fn create_a_named_pipe_only_this_user_opens(
    path: &Path,
    instance: NamedPipeInstance,
) -> io::Result<OwnedHandle> {
    create_a_named_pipe(
        path,
        instance,
        PIPE_UNLIMITED_INSTANCES,
        &SecurityDescriptorOwnedByThisUser::of_a_named_pipe_no_one_else_opens()?,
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
            PIPE_TYPE_MESSAGE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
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
pub(crate) fn owner_of_the_named_pipe(connected_client: &File) -> io::Result<NamedPipeOwner> {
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
