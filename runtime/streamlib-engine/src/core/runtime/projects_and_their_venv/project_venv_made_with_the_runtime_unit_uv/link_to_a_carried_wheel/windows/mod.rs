// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A hard link to a wheel, as a symlink takes a privilege an ordinary Windows account lacks. No
//! hard link crosses drives, so a project on another drive than the runtime holds a copy, and its
//! imports link to that copy.

use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
};

/// Make `link` stand for the wheel at `wheel`: a hard link, or a copy where none can be made.
pub(in super::super) fn link_a_wheel(wheel: &Path, link: &Path) -> std::io::Result<()> {
    std::fs::hard_link(wheel, link).or_else(|_| std::fs::copy(wheel, link).map(|_byte_count| ()))
}

/// Whether `link` already stands for the wheel at `wheel`: both are one file, or `link` is a copy
/// on another drive, which keeps the length and the time of what it copies.
pub(in super::super) fn a_link_stands_for_the_wheel(link: &Path, wheel: &Path) -> bool {
    let (Ok(link), Ok(wheel)) = (FileOnItsDrive::at(link), FileOnItsDrive::at(wheel)) else {
        return false;
    };
    if link.drive_serial_number == wheel.drive_serial_number {
        link.file_index == wheel.file_index
    } else {
        link.length_and_time_written == wheel.length_and_time_written
    }
}

/// The file each import links to for `carried_wheel`: the project's own link to it when it has one.
pub(in super::super) fn the_wheel_each_import_links_to(
    carried_wheel: &Path,
    links_directory_of_the_project: &Path,
) -> PathBuf {
    carried_wheel
        .file_name()
        .map(|file_name| links_directory_of_the_project.join(file_name))
        .filter(|link_of_the_project| link_of_the_project.is_file())
        .unwrap_or_else(|| carried_wheel.to_path_buf())
}

struct FileOnItsDrive {
    drive_serial_number: u32,
    file_index: (u32, u32),
    length_and_time_written: (u64, std::time::SystemTime),
}

impl FileOnItsDrive {
    fn at(path: &Path) -> std::io::Result<Self> {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: `file` keeps its handle open for the call, which writes `information` whole.
        let answered =
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) };
        if answered == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self {
            drive_serial_number: information.dwVolumeSerialNumber,
            file_index: (information.nFileIndexHigh, information.nFileIndexLow),
            length_and_time_written: (metadata.len(), metadata.modified()?),
        })
    }
}

#[cfg(test)]
mod tests;
