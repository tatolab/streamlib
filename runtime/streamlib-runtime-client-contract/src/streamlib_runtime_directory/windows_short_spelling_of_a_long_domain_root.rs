// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The iceoryx2 domain root of a user whose profile folder has a long name, such as
//! `firstname.lastname.COMPANY`: the same folder, by the short 8.3 names Windows keeps for it.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

use super::ICEORYX2_DOMAIN_ROOT_AND_PREFIX_BUDGET_BYTES;

/// `domain_root`, a folder inside `tatolab_folder`, by its folders' short names when it and a prefix of `prefix_bytes` take more than
/// the budget, and as it is when Windows keeps no short names for them.
///
/// Only the folders above Tatolab's own are shortened. They exist before any runtime does, so every
/// process of this user spells the root alike.
pub(super) fn spelled_within_the_budget(
    domain_root: PathBuf,
    tatolab_folder: &Path,
    prefix_bytes: usize,
) -> PathBuf {
    if domain_root.as_os_str().len() + prefix_bytes <= ICEORYX2_DOMAIN_ROOT_AND_PREFIX_BUDGET_BYTES
    {
        return domain_root;
    }
    let Some(folder_windows_keeps) = tatolab_folder.parent() else {
        return domain_root;
    };
    let Ok(folders_of_tatolab) = domain_root.strip_prefix(folder_windows_keeps) else {
        return domain_root;
    };
    match short_spelling_of(folder_windows_keeps) {
        Some(short_spelling) => short_spelling.join(folders_of_tatolab),
        None => domain_root,
    }
}

/// The existing `folder` by its 8.3 names, or `None` where Windows does not say them.
fn short_spelling_of(folder: &Path) -> Option<PathBuf> {
    let folder_nul_terminated: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut short_spelling = [0u16; 260];
    // SAFETY: the path ends in a nul, and the buffer is as long as it is said to be.
    let length = unsafe {
        GetShortPathNameW(
            folder_nul_terminated.as_ptr(),
            short_spelling.as_mut_ptr(),
            short_spelling.len() as u32,
        )
    } as usize;
    // Zero is a refusal, and a length past the buffer's is the room the path would need.
    (1..short_spelling.len())
        .contains(&length)
        .then(|| PathBuf::from(OsString::from_wide(&short_spelling[..length])))
}
