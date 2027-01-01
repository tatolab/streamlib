// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

pub(super) fn arm_the_browser_process_exit_watch(_browser_process_pid: libc::pid_t) {
    // SAFETY: prctl with PR_SET_PDEATHSIG takes a signal number and touches
    // nothing else.
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
    }
}
