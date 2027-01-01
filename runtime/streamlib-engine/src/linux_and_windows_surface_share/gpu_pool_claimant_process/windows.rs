// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Another process held by a handle, told from a later one of its pid by when it started.

use std::io;
use std::os::windows::io::{AsRawHandle as _, OwnedHandle};

use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    INFINITE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    WaitForSingleObject,
};

use streamlib_runtime_client_contract::windows_process::open_the_process;

use crate::core::child_process_lifetime::{
    end_the_opened_process, the_start_time_of_the_opened_process,
};

pub(super) struct AnotherProcessHeld {
    process: OwnedHandle,
}

impl AnotherProcessHeld {
    pub(super) fn hold(pid: u32) -> Result<Self, String> {
        open_the_process(
            pid,
            PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
        )
        .map(|process| Self { process })
        .map_err(|failure| {
            format!(
                "claimant process {pid} could not be held ({failure}), so its claim table column \
                 could never be cleared"
            )
        })
    }

    pub(super) fn incarnation_of_its_pid(&self) -> Result<u64, String> {
        the_start_time_of_the_opened_process(&self.process).map_err(|failure| {
            format!("Windows would not say when the claimant process started: {failure}")
        })
    }

    pub(super) fn kill(&self) -> io::Result<()> {
        end_the_opened_process(&self.process)
    }

    pub(super) fn has_exited(&self) -> bool {
        self.wait_for_its_exit(0).unwrap_or(false)
    }

    pub(super) fn wait_until_it_has_exited(&self) -> io::Result<()> {
        self.wait_for_its_exit(INFINITE).map(|_exited| ())
    }

    fn wait_for_its_exit(&self, timeout_ms: u32) -> io::Result<bool> {
        // SAFETY: the handle is open for the duration, with `PROCESS_SYNCHRONIZE`.
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), timeout_ms) } {
            WAIT_FAILED => Err(io::Error::last_os_error()),
            waited => Ok(waited == WAIT_OBJECT_0),
        }
    }
}

pub(super) fn incarnation_of_this_process() -> Result<u64, String> {
    AnotherProcessHeld::hold(std::process::id())?.incarnation_of_its_pid()
}
