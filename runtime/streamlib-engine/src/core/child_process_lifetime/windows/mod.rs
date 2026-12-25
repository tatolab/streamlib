// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a child is given and how it is watched and ended on Windows, which has
//! no signals: a child can be killed, and nothing gentler reaches one that has
//! no console.

mod job_objects_holding_child_processes;
#[cfg(test)]
mod tests;

pub use job_objects_holding_child_processes::hold_the_child_and_what_it_starts_in_a_job_of_its_own;

use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::os::windows::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, ExitStatus};
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use windows_sys::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, FILETIME, STATUS_CONTROL_C_EXIT, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, GetCurrentProcess, GetProcessTimes, OpenProcess,
    PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
    WaitForSingleObject,
};

use super::SignalToAChildProcess;

/// The exit code of a process [`SignalToAChildProcess::Kill`] ended.
const EXIT_CODE_OF_A_KILLED_PROCESS: u32 = 1;

/// The exit codes that are `NTSTATUS` errors, one of which Windows ends a process with on an
/// exception nothing handled.
const EXIT_CODES_OF_UNHANDLED_EXCEPTIONS: std::ops::RangeInclusive<u32> = 0xC000_0000..=0xCFFF_FFFF;

/// The longest path Windows names an executable by, in UTF-16 units.
const LONGEST_WINDOWS_PATH: usize = 32_768;

/// Give the child its own process group, out of a terminal Ctrl-C's reach, and
/// no console window, and end it when this process ends, however that is.
pub fn detach_child_from_the_terminal_and_bind_its_lifetime_to_ours(command: &mut Command) {
    job_objects_holding_child_processes::bind_every_process_started_from_here_on_to_this_one();
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

/// Nothing to take away: `std` opens every handle non-inheritable, and makes
/// only the standard streams it gives a child inheritable.
pub fn give_the_child_no_descriptor_beyond_stdio(_command: &mut Command) {}

/// Open process `process_id`, whose id no other process gets while the handle is open.
pub(crate) fn open_the_process(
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

fn the_process_has_ended(process: &OwnedHandle) -> bool {
    // SAFETY: the handle is open for the duration, with `PROCESS_SYNCHRONIZE`.
    unsafe { WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_OBJECT_0 }
}

/// Whether child `process_id` has exited. Its `Child` holds the process open,
/// which keeps its id from being handed to another.
pub fn a_child_process_has_exited_without_being_reaped(process_id: u32) -> bool {
    match open_the_process(process_id, PROCESS_SYNCHRONIZE) {
        Ok(process) => the_process_has_ended(&process),
        Err(not_opened) => not_opened.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32),
    }
}

/// Windows names no process as writing its crash dump.
pub fn a_child_process_is_writing_its_core_dump(_process_id: u32) -> bool {
    false
}

/// When the system started process `process_id`: a reused process id names a
/// process with another start time.
pub(crate) fn the_start_time_of_the_process(process_id: u32) -> Option<String> {
    let process = open_the_process(process_id, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let started = the_start_time_of_the_opened_process(&process).ok()?;
    Some(started.to_string())
}

/// When the system started a process opened with `PROCESS_QUERY_LIMITED_INFORMATION`, in
/// hundreds of nanoseconds since 1601.
pub(crate) fn the_start_time_of_the_opened_process(process: &OwnedHandle) -> std::io::Result<u64> {
    let mut started = FILETIME::default();
    let (mut exited, mut in_the_kernel, mut in_user_code) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: the handle is open and each out-parameter outlives the call.
    let read = unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &mut started,
            &mut exited,
            &mut in_the_kernel,
            &mut in_user_code,
        )
    };
    if read == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((u64::from(started.dwHighDateTime) << 32) | u64::from(started.dwLowDateTime))
}

/// The executable process `process_id` runs, canonical.
pub(crate) fn the_executable_of_the_process(process_id: u32) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt as _;

    let process = open_the_process(process_id, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut path = vec![0_u16; LONGEST_WINDOWS_PATH];
    let mut path_length = LONGEST_WINDOWS_PATH as u32;
    // SAFETY: the handle is open, and the buffer is as long as the length
    // passed, which the call replaces with the length it wrote.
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
    resolve_every_link_in(std::ffi::OsString::from_wide(&path)).ok()
}

/// Whether a running process has the id `process_id`.
pub(crate) fn the_process_exists(process_id: u32) -> bool {
    !a_child_process_has_exited_without_being_reaped(process_id)
}

/// Kill process `process_id` on [`SignalToAChildProcess::Kill`]; a gentler
/// signal has nothing to reach the child by, so the caller's wait runs out.
pub(crate) fn signal_the_process(process_id: u32, signal: SignalToAChildProcess) {
    match signal {
        SignalToAChildProcess::Interrupt | SignalToAChildProcess::Terminate => {}
        SignalToAChildProcess::Kill => {
            let _ = open_the_process(process_id, PROCESS_TERMINATE)
                .and_then(|process| end_the_opened_process(&process));
        }
    }
}

/// End a process opened with `PROCESS_TERMINATE`.
pub(crate) fn end_the_opened_process(process: &OwnedHandle) -> std::io::Result<()> {
    // SAFETY: the handle is open for the duration, with `PROCESS_TERMINATE`.
    if unsafe { TerminateProcess(process.as_raw_handle(), EXIT_CODE_OF_A_KILLED_PROCESS) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Kill the child that leads the group and every process it started, on
/// [`SignalToAChildProcess::Kill`]; a gentler signal reaches none of them.
pub(crate) fn signal_the_process_group(
    process_group_leader_id: u32,
    signal: SignalToAChildProcess,
) {
    if signal == SignalToAChildProcess::Kill
        && !job_objects_holding_child_processes::end_the_job_of_the_child(
            process_group_leader_id,
            EXIT_CODE_OF_A_KILLED_PROCESS,
        )
    {
        signal_the_process(process_group_leader_id, signal);
    }
}

/// The id a child's group must not have: a group is named by the process that
/// leads it, so this process's own id.
pub(crate) fn the_process_group_this_process_is_in() -> i32 {
    std::process::id() as i32
}

/// Whether a child ended on an exception nothing handled, such as an access
/// violation, rather than on a Ctrl-C.
pub(crate) fn the_exit_status_shows_a_crash(exit_status: &ExitStatus) -> bool {
    exit_status.code().is_some_and(|exit_code| {
        EXIT_CODES_OF_UNHANDLED_EXCEPTIONS.contains(&(exit_code as u32))
            && exit_code != STATUS_CONTROL_C_EXIT
    })
}

/// End this process with `exit_status`, running no exit hook, destructor or
/// library's unload.
pub(crate) fn end_this_process_running_no_exit_hook(exit_status: i32) -> ! {
    // SAFETY: the pseudo-handle for this process needs no closing.
    unsafe { TerminateProcess(GetCurrentProcess(), exit_status as u32) };
    std::process::abort()
}
