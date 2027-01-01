// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Another process held by a pidfd, told from a later one of its pid by when it started.

use std::io;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

pub(super) struct AnotherProcessHeld {
    pid: u32,
    pidfd: OwnedFd,
}

impl AnotherProcessHeld {
    pub(super) fn hold(pid: u32) -> Result<Self, String> {
        // SAFETY: pidfd_open takes a pid and a flags word and answers a fresh
        // fd or -1.
        let raw_pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
        if raw_pidfd < 0 {
            return Err(format!(
                "claimant process {pid} could not be held by a pidfd ({}), so its claim table \
                 column could never be cleared",
                io::Error::last_os_error()
            ));
        }
        Ok(Self {
            pid,
            // SAFETY: pidfd_open answered a fresh fd nothing else owns.
            pidfd: unsafe { OwnedFd::from_raw_fd(raw_pidfd as libc::c_int) },
        })
    }

    pub(super) fn incarnation_of_its_pid(&self) -> Result<u64, String> {
        incarnation_of_the_pid_of(self.pid)
    }

    pub(super) fn kill(&self) -> io::Result<()> {
        // SAFETY: a valid pidfd, a signal number, no siginfo and no flags.
        let signaled = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.pidfd.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        if signaled != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn has_exited(&self) -> bool {
        self.poll_for_its_exit(0).unwrap_or(false)
    }

    pub(super) fn wait_until_it_has_exited(&self) -> io::Result<()> {
        self.poll_for_its_exit(-1).map(|_exited| ())
    }

    fn poll_for_its_exit(&self, timeout_ms: libc::c_int) -> io::Result<bool> {
        let mut exit_readiness = libc::pollfd {
            fd: self.pidfd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            // SAFETY: one valid pollfd for the call's duration.
            let ready = unsafe { libc::poll(&mut exit_readiness, 1, timeout_ms) };
            if ready >= 0 {
                return Ok(ready > 0);
            }
            let failure = io::Error::last_os_error();
            if failure.kind() != io::ErrorKind::Interrupted {
                return Err(failure);
            }
        }
    }
}

pub(super) fn incarnation_of_this_process() -> Result<u64, String> {
    incarnation_of_the_pid_of(std::process::id())
}

/// Field 22 of `/proc/<pid>/stat`: when the process started, in clock ticks
/// since boot. Fields are counted after the parenthesised command name, which
/// may itself hold spaces and parentheses.
fn incarnation_of_the_pid_of(pid: u32) -> Result<u64, String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map_err(|failure| format!("reading /proc/{pid}/stat failed: {failure}"))?;
    incarnation_of_the_pid_in_a_proc_stat_line(&stat)
        .ok_or_else(|| format!("/proc/{pid}/stat states no start time"))
}

pub(super) fn incarnation_of_the_pid_in_a_proc_stat_line(stat: &str) -> Option<u64> {
    const FIELDS_AFTER_THE_COMMAND_NAME_BEFORE_THE_START_TIME: usize = 19;
    let (_, after_the_command_name) = stat.rsplit_once(')')?;
    after_the_command_name
        .split_ascii_whitespace()
        .nth(FIELDS_AFTER_THE_COMMAND_NAME_BEFORE_THE_START_TIME)?
        .parse()
        .ok()
}
