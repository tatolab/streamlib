// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A crash as an exception nothing handled: the filter that pins it, and the
//! record's file as it is reached from that filter.
//!
//! Rust ends a process that aborts, and Windows one whose heap or stack guard
//! is broken, without raising an exception a filter sees: such a run ends with
//! no line written.

use std::cell::Cell;
use std::convert::Infallible;
use std::fs::File;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::IntoRawHandle as _;
use std::path::Path;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{
    CloseHandle, EXCEPTION_ACCESS_VIOLATION, EXCEPTION_FLT_DIVIDE_BY_ZERO,
    EXCEPTION_ILLEGAL_INSTRUCTION, EXCEPTION_IN_PAGE_ERROR, EXCEPTION_INT_DIVIDE_BY_ZERO,
    EXCEPTION_PRIV_INSTRUCTION, EXCEPTION_STACK_OVERFLOW, HANDLE, NTSTATUS,
};
use windows_sys::Win32::Storage::FileSystem::{DeleteFileW, WriteFile};
use windows_sys::Win32::System::Diagnostics::Debug::{
    EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER,
    SetUnhandledExceptionFilter,
};

use super::{ProjectThisThreadWorksFor, pin_a_fatal_fault_on_the_crashing_threads_project};

/// The exceptions a crash is named by; any other is "an unhandled exception".
const EXCEPTIONS_PINNED_BY_NAME: [(NTSTATUS, &str); 7] = [
    (EXCEPTION_ACCESS_VIOLATION, "EXCEPTION_ACCESS_VIOLATION"),
    (EXCEPTION_IN_PAGE_ERROR, "EXCEPTION_IN_PAGE_ERROR"),
    (
        EXCEPTION_ILLEGAL_INSTRUCTION,
        "EXCEPTION_ILLEGAL_INSTRUCTION",
    ),
    (EXCEPTION_PRIV_INSTRUCTION, "EXCEPTION_PRIV_INSTRUCTION"),
    (EXCEPTION_STACK_OVERFLOW, "EXCEPTION_STACK_OVERFLOW"),
    (EXCEPTION_INT_DIVIDE_BY_ZERO, "EXCEPTION_INT_DIVIDE_BY_ZERO"),
    (EXCEPTION_FLT_DIVIDE_BY_ZERO, "EXCEPTION_FLT_DIVIDE_BY_ZERO"),
];

/// A path as `DeleteFileW` takes it: UTF-16 and NUL-terminated.
pub(super) type PathASystemCallTakes = Vec<u16>;

pub(super) fn the_path_as_a_system_call_takes_it(
    path: &Path,
) -> Result<PathASystemCallTakes, Infallible> {
    Ok(path.as_os_str().encode_wide().chain([0]).collect())
}

/// Create the record at `record_path` to append to. The runtime directory it
/// is in is its owner's alone, and what is made there inherits that.
pub(super) fn create_the_record_file(record_path: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .open(record_path)
}

pub(super) fn the_open_file_as_the_system_names_it(file: File) -> isize {
    file.into_raw_handle() as isize
}

pub(super) fn write_to_the_open_file(open_file: isize, bytes: &[u8]) {
    let mut written = 0;
    // SAFETY: the handle is the record's, open to append, and `bytes` and
    // `written` outlive the call.
    unsafe {
        WriteFile(
            open_file as HANDLE,
            bytes.as_ptr(),
            bytes.len() as u32,
            &mut written,
            std::ptr::null_mut(),
        )
    };
}

/// Close a file only this run's record holds.
pub(super) fn close_the_open_file(open_file: isize) {
    // SAFETY: the handle is the record's alone, and is closed once.
    unsafe { CloseHandle(open_file as HANDLE) };
}

pub(super) fn remove_the_file(path: &PathASystemCallTakes) {
    // SAFETY: the path is NUL-terminated.
    unsafe { DeleteFileW(path.as_ptr()) };
}

/// Nothing to do: Windows syncs no directory, and NTFS journals its entries.
pub(super) fn sync_the_directory_of(_record_path: &Path) {}

thread_local! {
    // Const and free of a destructor, so an exception filter reads it with no
    // allocation on any thread.
    static PROJECT_THIS_THREAD_WORKS_FOR: Cell<ProjectThisThreadWorksFor> =
        const { Cell::new(ProjectThisThreadWorksFor::NONE) };
}

/// Nothing to make: Windows gives every thread its room as it starts.
pub(super) fn make_room_for_the_project_each_thread_works_for() {}

/// Mark the calling thread as working for `project` until it is marked again,
/// returning what it worked for before.
pub(crate) fn mark_this_thread_as_working_for(
    project: ProjectThisThreadWorksFor,
) -> ProjectThisThreadWorksFor {
    PROJECT_THIS_THREAD_WORKS_FOR.replace(project)
}

/// The project the calling thread works for.
pub(super) fn the_project_this_thread_works_for() -> ProjectThisThreadWorksFor {
    PROJECT_THIS_THREAD_WORKS_FOR.get()
}

/// The filter this one displaced.
static FILTER_THE_CRASH_FILTER_DISPLACED: OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = OnceLock::new();

/// Install the filter Windows runs, on the crashing thread, for an exception
/// nothing handled.
pub(super) fn install_the_fatal_fault_handlers() {
    // SAFETY: the filter is a function of the shape Windows calls.
    let displaced = unsafe {
        SetUnhandledExceptionFilter(Some(pin_the_crash_on_the_threads_project_then_hand_it_on))
    };
    let _ = FILTER_THE_CRASH_FILTER_DISPLACED.set(displaced);
}

unsafe extern "system" fn pin_the_crash_on_the_threads_project_then_hand_it_on(
    exception: *const EXCEPTION_POINTERS,
) -> i32 {
    // SAFETY: Windows hands a filter the exception it is asked about, valid
    // for the call.
    let exception_code = unsafe {
        exception
            .as_ref()
            .and_then(|exception| exception.ExceptionRecord.as_ref())
    }
    .map(|exception_record| exception_record.ExceptionCode);
    let exception_name = EXCEPTIONS_PINNED_BY_NAME
        .iter()
        .find(|(pinned, _)| Some(*pinned) == exception_code)
        .map_or("an unhandled exception", |(_, exception_name)| {
            exception_name
        });
    pin_a_fatal_fault_on_the_crashing_threads_project(exception_name);
    match FILTER_THE_CRASH_FILTER_DISPLACED.get() {
        // SAFETY: the displaced filter takes what this one was given.
        Some(Some(displaced)) => unsafe { displaced(exception) },
        _ => EXCEPTION_CONTINUE_SEARCH,
    }
}
