// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Keeping a process that runs nodes at its rate while no window of it is in front.

/// Have this process's timed waits end on time, whatever window is in front.
///
/// Windows ends a wait on its 15.6 ms tick unless a process asks for a finer one, and Windows 11
/// drops both that and the full speed of a process whose windows are all hidden. The other systems
/// do neither to a process that owns no window, so there is nothing to ask for.
pub fn keep_this_process_at_its_full_rate_in_the_background() -> std::io::Result<()> {
    #[cfg(windows)]
    crate::windows::timer_resolution_and_power_throttling::ask_for_1_ms_waits_and_no_throttling()?;
    Ok(())
}
