// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Opening another process on Windows, the executable it runs, and ending this one.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::PathBuf;

use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, TerminateProcess,
};

/// Open process `process_id`, whose id no other process gets while the handle is open.
pub fn open_the_process(
    process_id: u32,
    access: PROCESS_ACCESS_RIGHTS,
) -> std::io::Result<OwnedHandle> {
    // SAFETY: `OpenProcess` takes scalars.
    let process = unsafe { OpenProcess(access, 0, process_id) };
    if process.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the handle was just opened, and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(process) })
}

/// The executable process `process_id` runs; `None` for one Windows does not let this user ask
/// about, as another user's process is.
pub fn the_executable_of_the_process(process_id: u32) -> Option<PathBuf> {
    const LONGEST_WINDOWS_PATH: usize = 32_768;
    let process = open_the_process(process_id, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut path = vec![0_u16; LONGEST_WINDOWS_PATH];
    let mut path_length = LONGEST_WINDOWS_PATH as u32;
    // SAFETY: the handle is open, and the buffer is as long as the length passed, which the call
    // replaces with the length it wrote.
    let named = unsafe {
        QueryFullProcessImageNameW(
            process.as_raw_handle(),
            PROCESS_NAME_WIN32,
            path.as_mut_ptr(),
            &mut path_length,
        )
    };
    if named == 0 {
        return None;
    }
    path.truncate(path_length as usize);
    Some(PathBuf::from(OsString::from_wide(&path)))
}

/// End this process with `exit_status` at once, running no exit handler, destructor or library's
/// unload.
pub fn end_this_process_running_no_exit_handler(exit_status: i32) -> ! {
    // SAFETY: the pseudo-handle names this process, which may always end itself.
    unsafe { TerminateProcess(GetCurrentProcess(), exit_status.cast_unsigned()) };
    // `TerminateProcess` returns while the threads are still being stopped.
    loop {
        std::thread::park();
    }
}
