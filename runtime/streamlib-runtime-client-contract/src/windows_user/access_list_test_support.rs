// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::Path;

use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};

use super::{
    MemoryWindowsAllocated, SecurityDescriptorOwnedByThisUser, nul_terminated_utf16,
    text_from_nul_terminated_utf16,
};

/// Every account the access list of the file or folder at `path` names, as the security
/// descriptor definition language writes it.
pub(crate) fn accounts_with_access_to(path: &Path) -> BTreeSet<String> {
    let path = nul_terminated_utf16(path.as_os_str());
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the path is nul-terminated, and `descriptor` receives an allocation taken over below.
    let failure = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    assert_eq!(failure, 0, "the access list could not be read");
    // SAFETY: the call above allocated it for this caller to free with `LocalFree`.
    accounts_named_by(&unsafe { MemoryWindowsAllocated::taking_over(descriptor) })
}

/// Every account the access list of the open object `handle` names.
pub(crate) fn accounts_with_access_to_the_open_object(handle: &OwnedHandle) -> BTreeSet<String> {
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the handle is open, and `descriptor` receives an allocation taken over below.
    let failure = unsafe {
        GetSecurityInfo(
            handle.as_raw_handle(),
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    assert_eq!(failure, 0, "the access list could not be read");
    // SAFETY: the call above allocated it for this caller to free with `LocalFree`.
    accounts_named_by(&unsafe { MemoryWindowsAllocated::taking_over(descriptor) })
}

/// The accounts an owner-only file or folder names: this user, SYSTEM and Administrators.
pub(crate) fn this_users_accounts() -> BTreeSet<String> {
    let accounts = accounts_named_by(
        &SecurityDescriptorOwnedByThisUser::of_a_file()
            .expect("the owner-only descriptor")
            .0,
    );
    assert_eq!(accounts.len(), 3, "{accounts:?}");
    accounts
}

/// Let every account on the machine read the folder at `path` and whatever is then made inside it
/// without an access list of its own.
pub(crate) fn let_everyone_read_what_is_made_inside(path: &Path) {
    const EVERYONE: &str = "*S-1-1-0:(OI)(CI)(R)";
    let granted = std::process::Command::new("icacls")
        .args([path.as_os_str(), OsStr::new("/grant"), OsStr::new(EVERYONE)])
        .output()
        .expect("icacls runs");
    assert!(granted.status.success(), "{granted:?}");
}

/// The last field of each `(type;flags;rights;object;inherited object;account)` entry.
fn accounts_named_by(descriptor: &MemoryWindowsAllocated) -> BTreeSet<String> {
    let mut definition = std::ptr::null_mut();
    // SAFETY: the descriptor is a valid one, and `definition` receives an allocation taken over
    // below.
    let converted = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor.0,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut definition,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(converted, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: the call above allocated it for this caller to free with `LocalFree`.
    let definition = unsafe { MemoryWindowsAllocated::taking_over(definition.cast()) };
    // SAFETY: the call above wrote a nul-terminated string there.
    let definition = unsafe { text_from_nul_terminated_utf16(definition.0.cast()) };
    definition
        .split('(')
        .skip(1)
        .map(|entry| {
            let entry = entry.split(')').next().expect("a split has a first part");
            entry
                .rsplit(';')
                .next()
                .expect("a split has a last part")
                .to_owned()
        })
        .collect()
}
