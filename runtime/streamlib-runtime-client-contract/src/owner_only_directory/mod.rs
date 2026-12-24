// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A directory only its owner reaches, whatever the process's own defaults are.
//!
//! On Unix that is mode 0o700, set whatever the umask is. iceoryx2 binds each listener's unix
//! datagram socket under a process-wide `umask(!permission)`, and from 0.10 that permission is
//! owner read-write only (`iceoryx2-bb-posix` `UnixDatagramReceiver::bind`, `iceoryx2-cal`
//! `SOCKET_PERMISSIONS`). A directory any other thread creates inside that window gets a umask of
//! 0o177 applied. iceoryx2's own `Directory::create` does not leave its directories to the umask
//! for that reason: it applies the intended permission after `mkdir`. This is the same rule for
//! ours.
//!
//! On Windows it is an access list naming this user, SYSTEM and Administrators, which nothing is
//! inherited into and which every file and folder made inside inherits.

use std::io;
use std::path::Path;

/// A directory only its owner can list, create entries in, or enter.
#[cfg(unix)]
pub const OWNER_ONLY_DIRECTORY_MODE: u32 = 0o700;

/// Create `path` and any missing parents, each reachable by its owner alone.
///
/// One level at a time, each made owner-only before the next is made inside it.
/// A level that already existed is left as it is.
pub fn create_an_owner_only_directory_and_its_missing_parents(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    let levels_this_call_creates: Vec<&Path> = path
        .ancestors()
        .take_while(|ancestor| !ancestor.as_os_str().is_empty() && !ancestor.exists())
        .collect();
    for level in levels_this_call_creates.into_iter().rev() {
        match create_an_owner_only_directory(level) {
            Ok(()) => {}
            Err(failure) if failure.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(failure) => return Err(failure),
        }
    }
    if path.is_dir() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} exists and is not a directory", path.display()),
        ))
    }
}

#[cfg(unix)]
fn create_an_owner_only_directory(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    std::fs::DirBuilder::new()
        .mode(OWNER_ONLY_DIRECTORY_MODE)
        .create(path)?;
    std::fs::set_permissions(
        path,
        std::fs::Permissions::from_mode(OWNER_ONLY_DIRECTORY_MODE),
    )
}

#[cfg(windows)]
use crate::windows_user::create_a_directory_only_this_user_reaches as create_an_owner_only_directory;

#[cfg(all(test, unix))]
mod tests;

#[cfg(all(test, windows))]
mod windows_tests;
