// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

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
    assert_ne!(read, 0, "{}", std::io::Error::last_os_error());
    let decided_and_throttled = [state.ControlMask, state.StateMask]
        .map(|mask| mask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED);
    assert_eq!(
        decided_and_throttled,
        [PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0]
    );
}
