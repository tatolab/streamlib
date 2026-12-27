// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Binds the life of a child process CEF started to the browser process that
//! started it.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as this_platform;
#[cfg(target_os = "macos")]
use macos as this_platform;
#[cfg(windows)]
use windows as this_platform;

/// How this platform numbers a process.
#[cfg(unix)]
type ProcessId = libc::pid_t;
/// How this platform numbers a process.
#[cfg(windows)]
type ProcessId = u32;

/// The switch the browser process appends to every child's command line,
/// naming the browser process whose life each child is bound to.
pub const BROWSER_PROCESS_PID_SWITCH_NAME: &str = "tatolab-browser-process-pid";

/// Ends this process when the browser process that launched it dies.
pub fn die_with_the_browser_process() {
    let Some(browser_process_pid) = browser_process_pid_named_in(std::env::args()) else {
        return;
    };
    // Armed before the parent check: a browser process that died earlier fails the
    // check, and one that dies later fires the watch.
    this_platform::arm_the_browser_process_exit_watch(browser_process_pid);
    #[cfg(unix)]
    // SAFETY: getppid takes nothing and cannot fail.
    if unsafe { libc::getppid() } != browser_process_pid {
        end_this_process_with_its_browser_process();
    }
}

fn browser_process_pid_named_in(
    command_line_arguments: impl IntoIterator<Item = String>,
) -> Option<ProcessId> {
    let switch_prefix = format!("--{BROWSER_PROCESS_PID_SWITCH_NAME}=");
    command_line_arguments.into_iter().find_map(|argument| {
        argument
            .strip_prefix(&switch_prefix)
            .and_then(|pid_text| pid_text.parse().ok())
    })
}

/// Exits at once, running no exit handlers, since CEF's threads may be live.
#[cfg(unix)]
fn end_this_process_with_its_browser_process() -> ! {
    // SAFETY: _exit ends the process and touches nothing else.
    unsafe { libc::_exit(0) }
}

#[cfg(test)]
mod tests;
