// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How finely this process's waits end, and whether Windows may slow it down.

use windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER;
use windows_sys::Win32::Media::{TIMERR_NOERROR, timeBeginPeriod};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
};

/// Ask for waits that end within a millisecond, for as long as this process runs, and opt out of
/// Windows slowing it down or ignoring that ask while its windows are hidden.
pub(crate) fn ask_for_1_ms_waits_and_no_throttling() -> std::io::Result<()> {
    const FINEST_PERIOD_ASKED_FOR_MS: u32 = 1;
    // SAFETY: takes a scalar. Windows undoes it when the process ends.
    let answer = unsafe { timeBeginPeriod(FINEST_PERIOD_ASKED_FOR_MS) };
    if answer != TIMERR_NOERROR {
        return Err(std::io::Error::other(format!(
            "timeBeginPeriod({FINEST_PERIOD_ASKED_FOR_MS}) answered {answer}"
        )));
    }
    refuse_every_throttling_this_windows_knows()
}

fn refuse_every_throttling_this_windows_knows() -> std::io::Result<()> {
    match refuse_throttling_of(
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    ) {
        // Windows 10 knows no throttling of the timer resolution, and never ignores it.
        Err(refusal) if refusal.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) => {
            refuse_throttling_of(PROCESS_POWER_THROTTLING_EXECUTION_SPEED)
        }
        answered => answered,
    }
}

fn refuse_throttling_of(throttled: u32) -> std::io::Result<()> {
    const NONE_OF_THEM: u32 = 0;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: throttled,
        StateMask: NONE_OF_THEM,
    };
    // SAFETY: the calling process's pseudo handle, and a struct of the size given, read during
    // the call.
    let set = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            std::ptr::from_ref(&state).cast(),
            std::mem::size_of_val(&state) as u32,
        )
    };
    if set == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
