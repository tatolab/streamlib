// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a Unix runtime keeps its live files: `$XDG_RUNTIME_DIR` on Linux when it is set, and a
//! per-user folder in the shared `/tmp` otherwise.

use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::{StreamlibRuntimeDirectory, StreamlibRuntimeDirectoryRefusal};
use crate::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;

/// The folder the resolver keeps inside `$XDG_RUNTIME_DIR`.
const STREAMLIB_FOLDER_INSIDE_XDG_RUNTIME_DIR: &str = "streamlib";

/// Every permission bit a group or other could hold.
const GROUP_AND_OTHER_PERMISSION_BITS: u32 = 0o077;

/// `$XDG_RUNTIME_DIR/streamlib`, when the platform honors that variable and it is set and non-empty.
fn the_streamlib_folder_inside_xdg_runtime_dir(
    xdg_runtime_dir: Option<OsString>,
    platform_is_linux: bool,
) -> Option<PathBuf> {
    xdg_runtime_dir
        .filter(|value| platform_is_linux && !value.is_empty())
        .map(|value| PathBuf::from(value).join(STREAMLIB_FOLDER_INSIDE_XDG_RUNTIME_DIR))
}

fn the_per_user_fallback_in(shared_temporary_directory: &Path, uid: u32) -> PathBuf {
    shared_temporary_directory.join(format!("streamlib-{uid}"))
}

/// The runtime's resolver with its inputs named, so every arm is testable without
/// touching the process environment or the machine's shared `/tmp`.
pub(super) fn resolve_streamlib_runtime_directory_for_the_runtime(
    xdg_runtime_dir: Option<OsString>,
    platform_is_linux: bool,
    shared_temporary_directory: &Path,
    uid: u32,
) -> Result<StreamlibRuntimeDirectory, StreamlibRuntimeDirectoryRefusal> {
    if let Some(path) =
        the_streamlib_folder_inside_xdg_runtime_dir(xdg_runtime_dir, platform_is_linux)
    {
        let directory = StreamlibRuntimeDirectory::with_its_iceoryx2_domain_inside(path);
        directory.create_owner_only()?;
        return Ok(directory);
    }

    let path = the_per_user_fallback_in(shared_temporary_directory, uid);
    match create_an_owner_only_directory_and_its_missing_parents(&path) {
        Ok(()) => {}
        // Whatever already stands at the path, a symlink included, is the
        // trust check's to name and refuse.
        Err(source) if source.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(source) => {
            return Err(StreamlibRuntimeDirectoryRefusal::CouldNotBeCreated { path, source });
        }
    }
    refuse_a_fallback_directory_this_uid_cannot_trust(&path, uid)?;
    Ok(StreamlibRuntimeDirectory::with_its_iceoryx2_domain_inside(
        path,
    ))
}

/// The reader's resolver with its inputs named. A reader creates nothing: the
/// `$XDG_RUNTIME_DIR` folder sits in a per-user directory and is returned
/// unchecked, and a fallback that does not exist yet holds nothing to trust.
pub(super) fn resolve_streamlib_runtime_directory_for_a_reader_without_creating(
    xdg_runtime_dir: Option<OsString>,
    platform_is_linux: bool,
    shared_temporary_directory: &Path,
    uid: u32,
) -> Result<StreamlibRuntimeDirectory, StreamlibRuntimeDirectoryRefusal> {
    if let Some(path) =
        the_streamlib_folder_inside_xdg_runtime_dir(xdg_runtime_dir, platform_is_linux)
    {
        return Ok(StreamlibRuntimeDirectory::with_its_iceoryx2_domain_inside(
            path,
        ));
    }

    let path = the_per_user_fallback_in(shared_temporary_directory, uid);
    let nothing_stands_at_the_fallback = matches!(
        std::fs::symlink_metadata(&path),
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound
    );
    if !nothing_stands_at_the_fallback {
        refuse_a_fallback_directory_this_uid_cannot_trust(&path, uid)?;
    }
    Ok(StreamlibRuntimeDirectory::with_its_iceoryx2_domain_inside(
        path,
    ))
}

/// The fallback lives in a directory every user can write, so it is trusted only
/// as a real directory the uid owns with no group or other bits.
fn refuse_a_fallback_directory_this_uid_cannot_trust(
    path: &Path,
    uid: u32,
) -> Result<(), StreamlibRuntimeDirectoryRefusal> {
    let refusal = |what_is_wrong: String| StreamlibRuntimeDirectoryRefusal::CannotBeTrusted {
        path: path.to_path_buf(),
        what_is_wrong,
    };
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|source| refusal(format!("it could not be inspected ({source})")))?;
    if metadata.file_type().is_symlink() {
        return Err(refusal("it is a symlink, not a directory".to_string()));
    }
    if !metadata.is_dir() {
        return Err(refusal("it is not a directory".to_string()));
    }
    if metadata.uid() != uid {
        return Err(refusal(format!(
            "it is owned by uid {}, not uid {uid}",
            metadata.uid()
        )));
    }
    let group_and_other_bits = metadata.mode() & GROUP_AND_OTHER_PERMISSION_BITS;
    if group_and_other_bits != 0 {
        return Err(refusal(format!(
            "its mode is {:o}, which grants group or other permissions",
            metadata.mode() & 0o7777
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
