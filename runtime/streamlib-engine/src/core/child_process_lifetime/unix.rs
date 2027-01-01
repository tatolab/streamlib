// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a child is given and how it is watched and signaled where processes fork and take
//! signals.

use std::path::PathBuf;
use std::process::{Command, ExitStatus};

use super::SignalToAChildProcess;
use crate::core::runtime::the_open_descriptor_limit;

/// Give the child its own process group, out of a terminal Ctrl-C's reach, and
/// on Linux a `SIGKILL` when this process dies. The `getppid` recheck catches
/// a parent that died between the fork and `PR_SET_PDEATHSIG`, which would
/// otherwise arm a signal that never fires.
pub fn detach_child_from_the_terminal_and_bind_its_lifetime_to_ours(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    #[cfg(target_os = "linux")]
    let spawning_process_id = std::process::id() as libc::pid_t;
    // SAFETY: everything called here is async-signal-safe, which is the
    // contract for a `pre_exec` closure running between fork and exec.
    unsafe {
        command.pre_exec(move || {
            if libc::setpgid(0, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            #[cfg(target_os = "linux")]
            {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::getppid() != spawning_process_id {
                    libc::_exit(1);
                }
            }
            Ok(())
        });
    }
}

/// The suffix Linux puts on `/proc/<pid>/exe` once the executable it names has
/// been replaced on disk.
#[cfg(target_os = "linux")]
const REPLACED_EXECUTABLE_SUFFIX: &str = " (deleted)";

/// The first descriptor past standard input, output and error.
const FIRST_DESCRIPTOR_PAST_STDIO: libc::c_uint = 3;

/// How far the per-descriptor fallback walks when the process's own limit is
/// higher than that; a descriptor above it is left as it is.
const DESCRIPTOR_SWEEP_FALLBACK_CEILING: u64 = 65_536;

/// Give the child no descriptor beyond its standard streams. Each is marked
/// close-on-exec rather than closed: std reports a failed `exec` over a pipe
/// it still holds here, and closing it would make a failure read as a start.
pub fn give_the_child_no_descriptor_beyond_stdio(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    // Read here rather than in the child: `getrlimit` is not on POSIX's
    // async-signal-safe list, and the answer cannot change for the child
    // between this call and its exec.
    let highest_descriptor_the_fallback_walks = highest_descriptor_the_fallback_walks();

    let sweep_every_descriptor_past_stdio = move || {
        if one_syscall_marked_every_descriptor_past_stdio_close_on_exec() {
            return Ok(());
        }
        // SAFETY: this closure is the `pre_exec` the call below registers, and
        // `fcntl` is all the fallback reaches for.
        unsafe {
            mark_each_descriptor_past_stdio_close_on_exec(highest_descriptor_the_fallback_walks)
        };
        Ok(())
    };
    // SAFETY: the closure calls only the `close_range` syscall and `fcntl`,
    // both async-signal-safe, which is the contract for a `pre_exec` closure
    // running between fork and exec.
    unsafe {
        command.pre_exec(sweep_every_descriptor_past_stdio);
    }
}

/// How far the per-descriptor fallback walks in this process, read before the
/// fork so the child never has to ask.
fn highest_descriptor_the_fallback_walks() -> libc::c_uint {
    // Clamped in the wide type: `rlim_cur` is 64-bit and `RLIM_INFINITY` is its
    // maximum, so narrowing first would wrap a large real limit down to a small
    // one and stop the sweep short.
    the_open_descriptor_limit().map_or(DESCRIPTOR_SWEEP_FALLBACK_CEILING, |descriptor_limit| {
        descriptor_limit
            .rlim_cur
            .min(DESCRIPTOR_SWEEP_FALLBACK_CEILING)
    }) as libc::c_uint
}

/// Ask the kernel to mark the whole range at once, and say whether it did.
///
/// The raw syscall rather than glibc's `close_range` wrapper: that symbol
/// arrived in glibc 2.34, and the release wheel is linked inside
/// `manylinux_2_28`, whose glibc is 2.28 — an extern reference would fail to
/// link there while every CI runner, on a newer glibc, links it happily. The
/// syscall itself needs only Linux 5.9, and 5.11 for the flag.
#[cfg(target_os = "linux")]
fn one_syscall_marked_every_descriptor_past_stdio_close_on_exec() -> bool {
    // SAFETY: a raw syscall with scalar arguments, async-signal-safe.
    let swept = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            libc::c_long::from(FIRST_DESCRIPTOR_PAST_STDIO),
            libc::c_long::from(libc::c_uint::MAX),
            libc::c_long::from(libc::CLOSE_RANGE_CLOEXEC),
        )
    };
    swept == 0
}

/// macOS has no `close_range`, so its children always take the fallback.
#[cfg(not(target_os = "linux"))]
fn one_syscall_marked_every_descriptor_past_stdio_close_on_exec() -> bool {
    false
}

/// Mark each descriptor past stdio close-on-exec, one at a time.
///
/// Reached on macOS always, and on a Linux kernel older than the
/// `CLOSE_RANGE_CLOEXEC` flag.
///
/// # Safety
///
/// Called only from a `pre_exec` closure. `fcntl` is on POSIX's
/// async-signal-safe list, which is what makes that legal.
unsafe fn mark_each_descriptor_past_stdio_close_on_exec(highest_descriptor: libc::c_uint) {
    for descriptor in FIRST_DESCRIPTOR_PAST_STDIO..highest_descriptor {
        let flags = unsafe { libc::fcntl(descriptor as libc::c_int, libc::F_GETFD) };
        if flags < 0 {
            continue;
        }
        unsafe {
            libc::fcntl(
                descriptor as libc::c_int,
                libc::F_SETFD,
                flags | libc::FD_CLOEXEC,
            )
        };
    }
}

/// Whether child `process_id` has exited, leaving it collectable but not
/// collected: the zombie keeps its pid, and the process group id equal to it,
/// from being handed to another process before a signal that follows.
pub fn a_child_process_has_exited_without_being_reaped(process_id: u32) -> bool {
    // SAFETY: a zeroed `siginfo_t` is a valid buffer for `waitid` to fill, and
    // the call reports rather than collects.
    let mut reported: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: `reported` is a valid, live `siginfo_t` for the duration.
    let waited = unsafe {
        libc::waitid(
            libc::P_PID,
            process_id as libc::id_t,
            &mut reported,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    // `WNOHANG` returns 0 with nothing reported while the child is still
    // running, and the zeroed pid is how that case is told from a real one.
    // macOS reports a child a signal stopped too, though only `WEXITED` is
    // asked for, so the code says whether it exited.
    waited == 0
        && reported_process_id(&reported) == process_id as libc::pid_t
        && matches!(
            reported.si_code,
            libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED
        )
}

/// Whether child `process_id` crashed and the kernel is still writing its core
/// dump, through which it reads as alive. A `SIGKILL` sent meanwhile replaces
/// the signal it crashed on in its exit status, so ask before sending one.
#[cfg(target_os = "linux")]
pub fn a_child_process_is_writing_its_core_dump(process_id: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{process_id}/status"))
        .is_ok_and(|status| a_proc_status_shows_a_core_dump_under_way(&status))
}

/// macOS names no process as writing its core dump.
#[cfg(not(target_os = "linux"))]
pub fn a_child_process_is_writing_its_core_dump(_process_id: u32) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn a_proc_status_shows_a_core_dump_under_way(status: &str) -> bool {
    status
        .lines()
        .filter_map(|line| line.strip_prefix("CoreDumping:"))
        .any(|under_way| under_way.trim() == "1")
}

#[cfg(target_os = "linux")]
fn reported_process_id(reported: &libc::siginfo_t) -> libc::pid_t {
    // SAFETY: `si_pid` reads the union arm a `SIGCHLD`-shaped report fills.
    unsafe { reported.si_pid() }
}

#[cfg(not(target_os = "linux"))]
fn reported_process_id(reported: &libc::siginfo_t) -> libc::pid_t {
    reported.si_pid
}

/// When the system started process `process_id`, in its own clock's units: a
/// reused process id names a process with another start time.
#[cfg(target_os = "linux")]
pub(crate) fn the_start_time_of_the_process(process_id: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{process_id}/stat")).ok()?;
    // `/proc/<pid>/stat`'s 22nd field; the fields after the parenthesised
    // command name start at the 3rd.
    let after_the_command_name = &stat[stat.rfind(')')? + 1..];
    after_the_command_name
        .split_whitespace()
        .nth(19)
        .map(str::to_string)
}

/// When the system started process `process_id`, to the microsecond.
#[cfg(target_os = "macos")]
pub(crate) fn the_start_time_of_the_process(process_id: u32) -> Option<String> {
    let process_id = libc::c_int::try_from(process_id).ok()?;
    let mut process_information = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let information_size = std::mem::size_of::<libc::proc_bsdinfo>();
    // SAFETY: the buffer is one `proc_bsdinfo` and that is the size passed;
    // `proc_pidinfo` writes at most that many bytes and returns how many.
    let written = unsafe {
        libc::proc_pidinfo(
            process_id,
            libc::PROC_PIDTBSDINFO,
            0,
            process_information.as_mut_ptr().cast(),
            libc::c_int::try_from(information_size).ok()?,
        )
    };
    if usize::try_from(written).ok()? != information_size {
        return None;
    }
    // SAFETY: `proc_pidinfo` filled the whole struct, which was zeroed first.
    let process_information = unsafe { process_information.assume_init() };
    Some(format!(
        "{}.{:06}",
        process_information.pbi_start_tvsec, process_information.pbi_start_tvusec
    ))
}

/// The executable process `process_id` runs, canonical.
#[cfg(target_os = "linux")]
pub(crate) fn the_executable_of_the_process(process_id: u32) -> Option<PathBuf> {
    let link = std::fs::read_link(format!("/proc/{process_id}/exe")).ok()?;
    let link = link.to_string_lossy();
    Some(PathBuf::from(
        link.strip_suffix(REPLACED_EXECUTABLE_SUFFIX)
            .unwrap_or(&link),
    ))
}

/// The executable process `process_id` runs, canonical.
#[cfg(target_os = "macos")]
pub(crate) fn the_executable_of_the_process(process_id: u32) -> Option<PathBuf> {
    let mut path_buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let process_id = libc::c_int::try_from(process_id).ok()?;
    // SAFETY: the buffer is `PROC_PIDPATHINFO_MAXSIZE` long and that is the
    // size passed; `proc_pidpath` writes at most that many bytes and returns
    // how many it wrote.
    let written = unsafe {
        libc::proc_pidpath(
            process_id,
            path_buffer.as_mut_ptr().cast(),
            path_buffer.len() as u32,
        )
    };
    let written = usize::try_from(written)
        .ok()
        .filter(|written| *written > 0)?;
    path_buffer.truncate(written);
    Some(PathBuf::from(
        String::from_utf8_lossy(&path_buffer).into_owned(),
    ))
}

/// Whether process `process_id` is child `child_id`: on Unix the child does its own work, with no
/// launcher between.
pub(crate) fn the_process_is_the_child_or_runs_for_it(process_id: u32, child_id: u32) -> bool {
    process_id == child_id
}

/// Whether a process, a zombie included, has the id `process_id`.
pub(crate) fn the_process_exists(process_id: u32) -> bool {
    let Ok(process_id) = libc::pid_t::try_from(process_id) else {
        return false;
    };
    // SAFETY: signal 0 delivers nothing; it only asks whether the process
    // exists.
    let signaled = unsafe { libc::kill(process_id, 0) } == 0;
    signaled || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

impl SignalToAChildProcess {
    fn signal_number(self) -> libc::c_int {
        match self {
            Self::Interrupt => libc::SIGINT,
            Self::Terminate => libc::SIGTERM,
            Self::Kill => libc::SIGKILL,
        }
    }
}

/// Send `signal` to process `process_id` alone. The caller holds that process
/// unreaped, or has shown the id still names it.
pub(crate) fn signal_the_process(process_id: u32, signal: SignalToAChildProcess) {
    if let Ok(process_id) = libc::pid_t::try_from(process_id) {
        // SAFETY: `kill` takes scalars and touches no memory of this process.
        unsafe { libc::kill(process_id, signal.signal_number()) };
    }
}

/// Send `signal` to every process in the group `process_group_leader_id` leads.
/// Async-signal-safe.
pub(crate) fn signal_the_process_group(
    process_group_leader_id: u32,
    signal: SignalToAChildProcess,
) {
    // SAFETY: `killpg` takes scalars and touches no memory of this process.
    unsafe {
        libc::killpg(
            process_group_leader_id as libc::pid_t,
            signal.signal_number(),
        )
    };
}

/// The id of the process group this process is in.
pub(crate) fn the_process_group_this_process_is_in() -> i32 {
    // SAFETY: `getpgrp` takes no arguments and cannot fail.
    unsafe { libc::getpgrp() }
}

/// Whether a child ended on a signal no [`SignalToAChildProcess`] is, such as
/// SIGSEGV, or left a core dump: it ended on its own.
pub(crate) fn the_exit_status_shows_a_crash(exit_status: &ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt as _;

    exit_status.core_dumped()
        || exit_status
            .signal()
            .is_some_and(|signal| ![libc::SIGINT, libc::SIGTERM, libc::SIGKILL].contains(&signal))
}

/// End this process with `exit_status`, running no exit hook or destructor.
/// Async-signal-safe.
pub(crate) fn end_this_process_running_no_exit_hook(exit_status: i32) -> ! {
    // SAFETY: `_exit` takes a scalar status and does not return.
    unsafe { libc::_exit(exit_status) }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Fail-without-fix: a crash whose core dump outlasts the watchdog's budget
    /// is ended by SIGKILL and reported as a stall.
    #[test]
    fn a_proc_status_shows_whether_a_core_dump_is_under_way() {
        assert!(a_proc_status_shows_a_core_dump_under_way(
            "Name:\tpython3\nState:\tD (disk sleep)\nCoreDumping:\t1\nThreads:\t4\n"
        ));
        assert!(!a_proc_status_shows_a_core_dump_under_way(
            "Name:\tpython3\nState:\tS (sleeping)\nCoreDumping:\t0\nThreads:\t1\n"
        ));
        assert!(!a_proc_status_shows_a_core_dump_under_way(
            "Name:\tpython3\n"
        ));
    }

    #[test]
    fn a_process_that_is_running_is_not_writing_its_core_dump() {
        assert!(!a_child_process_is_writing_its_core_dump(std::process::id()));
    }
}
