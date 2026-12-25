// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A test's temporary directory that a test running beside it cannot make
//! unenterable.
//!
//! iceoryx2 binds each listener's socket under a process-wide umask of 0o177,
//! so a `tempfile::tempdir()` another test's thread makes in that window comes
//! out 0o600: without its owner search bit, every path inside it is refused
//! with a permission error, even to the user who made it.

/// A temporary directory at exactly owner-only mode, even when it was made
/// while another test's thread was binding an iceoryx2 listener under its
/// process-wide umask.
pub fn a_temporary_directory_at_owner_only_mode() -> std::io::Result<tempfile::TempDir> {
    at_owner_only_mode(tempfile::tempdir()?)
}

/// A temporary directory at exactly owner-only mode whose path leaves room in a
/// listener's socket path for an iceoryx2 domain.
///
/// macOS resolves `TMPDIR` to a per-session `/var/folders/…` path of roughly
/// fifty bytes, which spends the whole budget before a domain name is
/// appended. `/tmp` is where the runtime directory resolves there anyway, so a
/// test domain under it matches what a real run gets.
pub fn a_temporary_directory_within_the_socket_path_budget() -> std::io::Result<tempfile::TempDir> {
    if cfg!(target_os = "macos") {
        at_owner_only_mode(tempfile::Builder::new().tempdir_in("/tmp")?)
    } else {
        a_temporary_directory_at_owner_only_mode()
    }
}

/// Give `temporary_directory` exactly owner-only mode, whatever umask it was
/// made under.
#[cfg(unix)]
pub fn at_owner_only_mode(
    temporary_directory: tempfile::TempDir,
) -> std::io::Result<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        temporary_directory.path(),
        std::fs::Permissions::from_mode(
            streamlib_runtime_client_contract::owner_only_directory::OWNER_ONLY_DIRECTORY_MODE,
        ),
    )?;
    Ok(temporary_directory)
}

/// `temporary_directory` as it is: Windows makes it inside this user's own folder, whose access
/// list it inherits.
#[cfg(windows)]
pub fn at_owner_only_mode(
    temporary_directory: tempfile::TempDir,
) -> std::io::Result<tempfile::TempDir> {
    Ok(temporary_directory)
}

#[cfg(all(test, unix))]
mod tests;
