// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What every child process the runtime starts is given before it runs — a
//! process group of its own, on Linux and Windows a lifetime bound to the runtime's, no
//! descriptor beyond its standard streams — how its exit is seen without freeing its pid,
//! and how it is signaled.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as this_system;
#[cfg(windows)]
use windows as this_system;

#[cfg(windows)]
pub use windows::hold_the_child_and_what_it_starts_in_a_job_of_its_own;
#[cfg(windows)]
pub(crate) use windows::{
    end_the_opened_process, the_processes_in_the_job_of_the_child,
    the_start_time_of_the_opened_process,
};

pub use this_system::{
    a_child_process_has_exited_without_being_reaped, a_child_process_is_writing_its_core_dump,
    detach_child_from_the_terminal_and_bind_its_lifetime_to_ours,
    give_the_child_no_descriptor_beyond_stdio,
};
pub(crate) use this_system::{
    end_this_process_running_no_exit_hook, signal_the_process, signal_the_process_group,
    the_executable_of_the_process, the_exit_status_shows_a_crash, the_process_exists,
    the_process_group_this_process_is_in, the_process_is_the_child_or_runs_for_it,
    the_start_time_of_the_process,
};

/// What a child process the runtime started is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignalToAChildProcess {
    /// Break out of the call it is in, as a Ctrl-C does.
    Interrupt,
    /// End, given the chance to finish first.
    Terminate,
    /// End now.
    Kill,
}
