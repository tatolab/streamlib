// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER;
use windows_sys::Win32::System::Threading::GetProcessInformation;

use super::*;

#[test]
fn windows_is_told_never_to_slow_this_process_down() {
    refuse_every_throttling_this_windows_knows().expect("Windows takes the refusal");

    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: 0,
        StateMask: u32::MAX,
    };
    // SAFETY: the calling process's pseudo handle, and a struct of the size given, written during
    // the call.
    let read = unsafe {
        GetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            std::ptr::from_mut(&mut state).cast(),
            std::mem::size_of_val(&state) as u32,
        )
    };
    if read == 0 {
        // Windows 10 takes the refusal but does not answer what was decided.
        let refusal = std::io::Error::last_os_error();
        assert_eq!(
            refusal.raw_os_error(),
            Some(ERROR_INVALID_PARAMETER as i32),
            "{refusal}"
        );
        return;
    }
    let decided_and_throttled = [state.ControlMask, state.StateMask]
        .map(|mask| mask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED);
    assert_eq!(
        decided_and_throttled,
        [PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0]
    );
}
