// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node thread's priority, within the process's own priority class.

use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_TIME_CRITICAL,
};

use crate::core::execution::ThreadPriority;
use crate::core::{Error, Result};

/// Give the calling thread `priority`: time critical for `RealTime`, highest
/// for `High`, and nothing to do for `Normal`.
pub(crate) fn apply_thread_priority(priority: ThreadPriority) -> Result<()> {
    let windows_priority = match priority {
        ThreadPriority::RealTime => THREAD_PRIORITY_TIME_CRITICAL,
        ThreadPriority::High => THREAD_PRIORITY_HIGHEST,
        ThreadPriority::Normal => return Ok(()),
    };
    // SAFETY: the calling thread's pseudo handle, valid for the call.
    if unsafe { SetThreadPriority(GetCurrentThread(), windows_priority) } == 0 {
        return Err(Error::Runtime(format!(
            "SetThreadPriority failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(())
}
