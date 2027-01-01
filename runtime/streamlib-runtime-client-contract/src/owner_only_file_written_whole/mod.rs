// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A file only its owner reads, replaced whole or not at all: the comp
//! records.

use crate::once_no_program_holds_it::{
    move_once_no_program_holds_it, remove_a_file_once_no_program_holds_it,
};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Only the owner reads or writes the file.
#[cfg(unix)]
pub const OWNER_ONLY_FILE_MODE: u32 = 0o600;

/// Write `contents` to `path` whole or not at all: to an owner-only temporary
/// file beside it — hidden, `.<name>.<pid>.<n>.tmp` — synced, then renamed over
/// it, its directory synced after, best effort.
pub fn write_an_owner_only_file_whole(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let temporary_path = a_temporary_path_beside(path);
    let written = create_an_owner_only_file(&temporary_path)
        .and_then(|mut temporary_file| {
            temporary_file.write_all(contents)?;
            temporary_file.sync_all()
        })
        .and_then(|()| move_once_no_program_holds_it(&temporary_path, path));
    if let Err(write_failure) = written {
        let _ = remove_a_file_once_no_program_holds_it(&temporary_path);
        return Err(write_failure);
    }
    if let Some(directory) = path.parent()
        && let Ok(directory) = std::fs::File::open(directory)
    {
        let _ = directory.sync_all();
    }
    Ok(())
}

/// Make `path` a new empty file only its owner reads or writes, refusing one that is there.
#[cfg(unix)]
pub fn create_an_owner_only_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;

    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(OWNER_ONLY_FILE_MODE)
        .open(path)
}

#[cfg(windows)]
pub use crate::windows_user::create_a_file_only_this_user_reaches as create_an_owner_only_file;

fn a_temporary_path_beside(path: &Path) -> PathBuf {
    static TEMPORARY_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);
    let file_name = path
        .file_name()
        .map(|file_name| file_name.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        TEMPORARY_FILE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

#[cfg(test)]
mod tests;
