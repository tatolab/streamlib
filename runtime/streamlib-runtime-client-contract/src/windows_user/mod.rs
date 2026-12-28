// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The Windows account this process runs as, and the files and folders made for it alone.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, Prefix};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{GENERIC_WRITE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// This process's user as a security identifier, such as `S-1-5-21-…-1001`: what names a Windows
/// account whatever its display name is.
pub(crate) fn this_users_security_identifier() -> io::Result<&'static str> {
    static THIS_USERS_SECURITY_IDENTIFIER: OnceLock<String> = OnceLock::new();
    if let Some(identifier) = THIS_USERS_SECURITY_IDENTIFIER.get() {
        return Ok(identifier);
    }
    let identifier = read_this_users_security_identifier()?;
    Ok(THIS_USERS_SECURITY_IDENTIFIER.get_or_init(|| identifier))
}

/// Create the directory `path`, reachable by this user, SYSTEM and Administrators alone, as is
/// everything made inside it.
pub(crate) fn create_a_directory_only_this_user_reaches(path: &Path) -> io::Result<()> {
    let security_descriptor = SecurityDescriptorOwnedByThisUser::inherited_by_what_is_inside()?;
    let path = path_as_windows_reads_it_at_any_length(path)?;
    // SAFETY: the path is nul-terminated, and the attributes and the descriptor they point at
    // outlive the call.
    let created = unsafe { CreateDirectoryW(path.as_ptr(), &security_descriptor.attributes()) };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Create the file `path` for writing, reachable by this user, SYSTEM and Administrators alone,
/// refusing a path where something already stands.
pub(crate) fn create_a_file_only_this_user_reaches(path: &Path) -> io::Result<std::fs::File> {
    let security_descriptor = SecurityDescriptorOwnedByThisUser::of_a_file()?;
    let path = path_as_windows_reads_it_at_any_length(path)?;
    // SAFETY: the path is nul-terminated, and the attributes and the descriptor they point at
    // outlive the call.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            &security_descriptor.attributes(),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call above just opened this handle and nothing else holds it.
    Ok(unsafe { std::fs::File::from_raw_handle(handle) })
}

/// A security descriptor owned by this user whose access list grants this user, SYSTEM and
/// Administrators everything, and inherits nothing from the folder above.
pub(crate) struct SecurityDescriptorOwnedByThisUser(MemoryWindowsAllocated);

impl SecurityDescriptorOwnedByThisUser {
    fn of_a_file() -> io::Result<Self> {
        Self::with_access_entries("", "")
    }

    fn inherited_by_what_is_inside() -> io::Result<Self> {
        Self::with_access_entries("OICI", "")
    }

    pub(crate) fn of_a_named_object_no_one_else_opens() -> io::Result<Self> {
        Self::with_access_entries("", "")
    }

    /// Every account on the machine may also open the pipe to read it.
    pub(crate) fn of_a_named_pipe_everyone_may_read() -> io::Result<Self> {
        Self::with_access_entries("", "(A;;FR;;;WD)")
    }

    /// `access_entry_flags` are the security descriptor definition language's inheritance flags,
    /// and `further_access_entries` whole entries of it.
    fn with_access_entries(
        access_entry_flags: &str,
        further_access_entries: &str,
    ) -> io::Result<Self> {
        let this_user = this_users_security_identifier()?;
        let definition = nul_terminated_utf16(OsStr::new(&format!(
            "O:{this_user}D:P(A;{access_entry_flags};FA;;;{this_user})\
             (A;{access_entry_flags};FA;;;SY)(A;{access_entry_flags};FA;;;BA)\
             {further_access_entries}"
        )));
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: the definition is nul-terminated, and `descriptor` receives an allocation this
        // function takes over.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                definition.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if converted == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call above allocated it for this caller to free with `LocalFree`.
        Ok(Self(unsafe {
            MemoryWindowsAllocated::taking_over(descriptor)
        }))
    }

    /// The attributes a create call takes; they point into `self`.
    pub(crate) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: 0,
        }
    }
}

/// Memory a Windows call allocated for its caller to free with `LocalFree`.
pub(crate) struct MemoryWindowsAllocated(HLOCAL);

impl MemoryWindowsAllocated {
    /// Take over freeing `allocation`.
    ///
    /// # Safety
    ///
    /// A Windows call documented to be freed with `LocalFree` allocated it, and nothing else
    /// frees it.
    pub(crate) unsafe fn taking_over(allocation: HLOCAL) -> Self {
        Self(allocation)
    }
}

impl Drop for MemoryWindowsAllocated {
    fn drop(&mut self) {
        // SAFETY: whoever built this handed over an allocation to be freed this way, once.
        unsafe { LocalFree(self.0) };
    }
}

fn read_this_users_security_identifier() -> io::Result<String> {
    let mut token = std::ptr::null_mut();
    // SAFETY: the pseudo handle of this process needs no closing, and `token` receives a handle
    // this function takes over.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call above just opened this handle and nothing else holds it.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };

    let mut token_user_bytes = 0u32;
    // SAFETY: a null buffer of length 0 only asks how many bytes the answer takes.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            std::ptr::null_mut(),
            0,
            &mut token_user_bytes,
        )
    };
    if token_user_bytes == 0 {
        return Err(io::Error::last_os_error());
    }
    // `TOKEN_USER` holds a pointer, so its buffer is one of 8-byte words.
    let mut token_user = vec![0u64; (token_user_bytes as usize).div_ceil(size_of::<u64>())];
    // SAFETY: the buffer holds at least the `token_user_bytes` it is said to.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            token_user.as_mut_ptr().cast(),
            token_user_bytes,
            &mut token_user_bytes,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }

    // SAFETY: the call above filled the aligned buffer with a `TOKEN_USER` whose identifier points
    // into the same buffer, which outlives the call.
    unsafe {
        let token_user = &*token_user.as_ptr().cast::<TOKEN_USER>();
        security_identifier_as_text(token_user.User.Sid)
    }
}

/// `security_identifier` as Windows writes one, such as `S-1-5-21-…-1001`.
///
/// # Safety
///
/// `security_identifier` points at a valid security identifier.
pub(crate) unsafe fn security_identifier_as_text(security_identifier: PSID) -> io::Result<String> {
    let mut identifier = std::ptr::null_mut();
    // SAFETY: the caller vouches for the identifier, and the out-pointer receives an allocation
    // this function takes over.
    if unsafe { ConvertSidToStringSidW(security_identifier, &mut identifier) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call above allocated it for this caller to free with `LocalFree`.
    let identifier = unsafe { MemoryWindowsAllocated::taking_over(identifier.cast()) };
    // SAFETY: the call above wrote a nul-terminated string there.
    Ok(unsafe { text_from_nul_terminated_utf16(identifier.0.cast()) })
}

/// The text at `nul_terminated`.
///
/// # Safety
///
/// `nul_terminated` points at UTF-16 that a nul ends.
unsafe fn text_from_nul_terminated_utf16(nul_terminated: *const u16) -> String {
    let units_before_the_nul = (0..)
        // SAFETY: every unit up to and including the nul may be read, and the search stops there.
        .take_while(|&index| unsafe { *nul_terminated.add(index) } != 0)
        .count();
    // SAFETY: exactly those units were just read.
    String::from_utf16_lossy(unsafe {
        std::slice::from_raw_parts(nul_terminated, units_before_the_nul)
    })
}

pub(crate) fn nul_terminated_utf16(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// `path` absolute and with the `\\?\` prefix, without which `CreateDirectoryW` takes no path of
/// 248 characters or more.
fn path_as_windows_reads_it_at_any_length(path: &Path) -> io::Result<Vec<u16>> {
    let absolute = std::path::absolute(path)?;
    let prefix = match absolute.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(_) => Some((r"\\?\", 0)),
            Prefix::UNC(_, _) => Some((r"\\?\UNC\", 2)),
            _ => None,
        },
        _ => None,
    };
    let (long_path_prefix, units_the_prefix_replaces) = prefix.unwrap_or(("", 0));
    let path_as_read: Vec<u16> = long_path_prefix
        .encode_utf16()
        .chain(
            absolute
                .as_os_str()
                .encode_wide()
                .skip(units_the_prefix_replaces),
        )
        .collect();
    if path_as_read.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} holds a nul character", path.display()),
        ));
    }
    Ok(path_as_read.into_iter().chain(std::iter::once(0)).collect())
}

#[cfg(test)]
pub(crate) mod access_list_test_support;
#[cfg(test)]
mod tests;
