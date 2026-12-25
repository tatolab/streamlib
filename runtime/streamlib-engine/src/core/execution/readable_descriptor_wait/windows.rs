// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle, RawHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
    TIMER_ALL_ACCESS, WaitForMultipleObjects, WaitForSingleObject,
};

use super::ReadableDescriptorsFound;

thread_local! {
    static TIMER_BOUNDING_THIS_THREADS_WAITS: std::io::Result<TimerBoundingAWait> =
        TimerBoundingAWait::create();
}

/// A timer that ends a wait within a millisecond of when it is asked to, where a wait's own
/// timeout ends on the system tick, up to 16 ms late.
struct TimerBoundingAWait {
    timer: OwnedHandle,
}

impl TimerBoundingAWait {
    fn create() -> std::io::Result<Self> {
        // SAFETY: null attributes and a null name are allowed. The handle is checked below.
        let timer = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        if timer.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the handle was just made, and nothing else owns it.
        Ok(Self {
            timer: unsafe { OwnedHandle::from_raw_handle(timer) },
        })
    }

    /// Have the timer signal once `after` has passed, and not before.
    fn signal_after(&self, after: Duration) -> std::io::Result<RawHandle> {
        const SIGNALS_ONCE: i32 = 0;
        const LEAVES_A_SLEEPING_COMPUTER_ASLEEP: i32 = 0;

        let hundreds_of_ns = i64::try_from(after.as_nanos().div_ceil(100)).unwrap_or(i64::MAX);
        // Negative counts from now.
        let due = -hundreds_of_ns;
        // SAFETY: `due` is read during the call, and the timer has no completion routine.
        let set = unsafe {
            SetWaitableTimer(
                self.timer.as_raw_handle(),
                &due,
                SIGNALS_ONCE,
                None,
                std::ptr::null(),
                LEAVES_A_SLEEPING_COMPUTER_ASLEEP,
            )
        };
        if set == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(self.timer.as_raw_handle())
    }
}

pub(super) fn readable_within(
    waited: &[RawHandle],
    longest_wait: Duration,
) -> std::io::Result<ReadableDescriptorsFound> {
    let found_now = signaled_now(waited)?;
    if !found_now.is_empty() || longest_wait.is_zero() {
        return Ok(found_now);
    }
    TIMER_BOUNDING_THIS_THREADS_WAITS.with(|timer| {
        let mut handles = waited.to_vec();
        let timer = timer
            .as_ref()
            .ok()
            .and_then(|timer| timer.signal_after(longest_wait).ok());
        let timeout_ms = match timer {
            Some(timer) => {
                handles.push(timer);
                INFINITE
            }
            // Windows 10 before version 1803 makes no such timer.
            None if waited.is_empty() => {
                std::thread::sleep(longest_wait);
                return Ok(ReadableDescriptorsFound::default());
            }
            None => {
                u32::try_from(longest_wait.as_nanos().div_ceil(1_000_000)).unwrap_or(INFINITE - 1)
            }
        };
        const WAKE_ON_ANY_ONE: i32 = 0;
        // SAFETY: the caller keeps each handle open, the timer lives as long as its thread, and
        // the count is the array's length, which is never 0.
        let woken = unsafe {
            WaitForMultipleObjects(
                handles.len() as u32,
                handles.as_ptr(),
                WAKE_ON_ANY_ONE,
                timeout_ms,
            )
        };
        if woken == WAIT_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        // The wait names only the first signaled, so each is asked in turn.
        signaled_now(waited)
    })
}

fn signaled_now(waited: &[RawHandle]) -> std::io::Result<ReadableDescriptorsFound> {
    let mut found = ReadableDescriptorsFound::default();
    for (index, &handle) in waited.iter().enumerate() {
        // SAFETY: the caller keeps each handle open.
        match unsafe { WaitForSingleObject(handle, 0) } {
            WAIT_OBJECT_0 => found.insert(index),
            WAIT_FAILED => return Err(std::io::Error::last_os_error()),
            _ => {}
        }
    }
    Ok(found)
}
