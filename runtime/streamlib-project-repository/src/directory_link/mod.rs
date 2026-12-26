// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A directory standing at a second path: a symbolic link on Unix and a junction on Windows, where
//! a symbolic link takes a privilege an ordinary account lacks.

use std::io;
use std::path::Path;

use streamlib_runtime_client_contract::once_no_program_holds_it::{
    remove_a_file_once_no_program_holds_it, remove_an_empty_folder_once_no_program_holds_it,
};

/// Make `link` stand for `linked_directory`, an absolute path.
#[cfg(unix)]
pub fn link_a_directory(linked_directory: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(linked_directory, link)
}

/// Make `link` a junction to `linked_directory`, an absolute path. A drive whose file system has no
/// junctions, as exFAT has none, is refused in words a person can act on.
#[cfg(windows)]
pub fn link_a_directory(linked_directory: &Path, link: &Path) -> io::Result<()> {
    let nothing_was_there = link.symlink_metadata().is_err();
    junction::create(linked_directory, link).map_err(|refused| {
        if nothing_was_there {
            // The folder a junction is made of, which stays behind empty.
            let _ = remove_an_empty_folder_once_no_program_holds_it(link);
        }
        the_refusal_in_a_persons_words(refused, link)
    })
}

#[cfg(windows)]
fn the_refusal_in_a_persons_words(refused: io::Error, link: &Path) -> io::Error {
    /// `ERROR_INVALID_FUNCTION`: the file system has no such operation.
    const THE_FILE_SYSTEM_HAS_NO_JUNCTIONS: i32 = 1;
    if refused.raw_os_error() != Some(THE_FILE_SYSTEM_HAS_NO_JUNCTIONS) {
        return refused;
    }
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "{} is on a drive that cannot link folders, as one formatted as exFAT or FAT32 cannot. \
             Move the project to a drive formatted as NTFS, such as this PC's own",
            link.display()
        ),
    )
}

/// Whether what `metadata` describes, read without following a link, is a link
/// [`remove_a_directory_link`] removes, whether or not the directory it stands for is still there.
#[cfg(unix)]
pub fn stands_for_a_directory(metadata: &std::fs::Metadata) -> bool {
    metadata.is_symlink()
}

/// Whether what `metadata` describes, read without following a link, is a link
/// [`remove_a_directory_link`] removes, whether or not the directory it stands for is still there.
#[cfg(windows)]
pub fn stands_for_a_directory(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::FileTypeExt as _;

    metadata.file_type().is_symlink_dir()
}

/// Remove `link` and leave the directory it stands for as it is.
pub fn remove_a_directory_link(link: &Path) -> io::Result<()> {
    if cfg!(windows) {
        remove_an_empty_folder_once_no_program_holds_it(link)
    } else {
        remove_a_file_once_no_program_holds_it(link)
    }
}

#[cfg(test)]
mod tests;
