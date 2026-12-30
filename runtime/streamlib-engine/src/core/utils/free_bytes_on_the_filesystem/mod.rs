// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::Path;

/// Free bytes this process may still write on the filesystem holding `path`, or `None` where it
/// cannot be read.
#[cfg(unix)]
pub(crate) fn free_bytes_on_the_filesystem_holding(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;

    let path_with_terminator = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut filesystem_statistics = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the path is NUL-terminated and the out-parameter is a live,
    // correctly-sized allocation `statvfs` fills on success.
    let read_succeeded = unsafe {
        libc::statvfs(
            path_with_terminator.as_ptr(),
            filesystem_statistics.as_mut_ptr(),
        )
    } == 0;
    if !read_succeeded {
        return None;
    }
    // SAFETY: `statvfs` returned success, so it initialized the struct.
    let filesystem_statistics = unsafe { filesystem_statistics.assume_init() };
    // POSIX counts `f_bavail` in `f_frsize` units — the fundamental block size —
    // never in `f_bsize`, which is only the preferred I/O size. They are equal on
    // tmpfs, so reading the wrong one is right there by coincidence rather than by
    // contract. A filesystem reporting no fundamental size falls back to it.
    let block_bytes = match filesystem_statistics.f_frsize {
        0 => filesystem_statistics.f_bsize,
        fundamental_block_bytes => fundamental_block_bytes,
    };
    // `f_bavail` is 32 bits wide on macOS and 64 on Linux.
    u64::try_from(u128::from(block_bytes) * u128::from(filesystem_statistics.f_bavail)).ok()
}

/// Free bytes this process may still write on the filesystem holding `path`, or `None` where it
/// cannot be read.
#[cfg(windows)]
pub(crate) fn free_bytes_on_the_filesystem_holding(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;

    let path_with_terminator: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut free_bytes = 0;
    // SAFETY: the path is NUL-terminated, the out-parameter is live, and Windows takes a null
    // pointer for each of the two counts left out.
    let read_succeeded = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            path_with_terminator.as_ptr(),
            &mut free_bytes,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0;
    read_succeeded.then_some(free_bytes)
}

#[cfg(test)]
mod tests;
