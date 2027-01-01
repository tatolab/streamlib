// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node thread's priority: the multimedia scheduler's for a realtime one, else one within the
//! process's own priority class.

use windows_sys::Win32::System::Threading::{
    AvSetMmThreadCharacteristicsW, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    THREAD_PRIORITY_TIME_CRITICAL,
};
use windows_sys::w;

use crate::core::execution::ThreadPriority;
use crate::core::{Error, Result};

/// Give the calling thread `priority`: the multimedia scheduler's "Pro Audio" task for
/// `RealTime`, or time critical where that is refused, highest for `High`, and nothing to do for
/// `Normal`.
pub(crate) fn apply_thread_priority(priority: ThreadPriority) -> Result<()> {
    let windows_priority = match priority {
        ThreadPriority::RealTime => match schedule_the_calling_thread_as_pro_audio() {
            Ok(()) => return Ok(()),
            Err(refusal) => {
                tracing::warn!(
                    %refusal,
                    "the multimedia scheduler refused a realtime thread; it runs time critical"
                );
                THREAD_PRIORITY_TIME_CRITICAL
            }
        },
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

/// Hand the calling thread to the multimedia scheduler, which holds it until the thread ends.
fn schedule_the_calling_thread_as_pro_audio() -> std::io::Result<()> {
    let mut task_index_windows_picks = 0;
    // SAFETY: a static null-terminated name, and an index that outlives the call.
    let registered = unsafe {
        AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &raw mut task_index_windows_picks)
    };
    if registered.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
