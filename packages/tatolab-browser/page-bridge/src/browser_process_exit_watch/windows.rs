// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::windows_event::wait_for_the_first_of;
use streamlib_runtime_client_contract::windows_process::{
    end_this_process_running_no_exit_handler, open_the_process,
};
use windows_sys::Win32::System::Threading::{INFINITE, PROCESS_SYNCHRONIZE};

/// A browser process that ended before this ran either no longer opens, or opens
/// while another process holds it and then ends the wait at once.
pub(super) fn arm_the_browser_process_exit_watch(browser_process_id: u32) {
    let Ok(browser_process) = open_the_process(browser_process_id, PROCESS_SYNCHRONIZE) else {
        end_this_process_with_its_browser_process();
    };
    std::thread::Builder::new()
        .name("tatolab-browser-process-exit-watch".to_string())
        .spawn(move || {
            let _ = wait_for_the_first_of(&[&browser_process], INFINITE);
            end_this_process_with_its_browser_process();
        })
        .unwrap_or_else(|_| end_this_process_with_its_browser_process());
}

/// Runs no exit handlers, since CEF's threads may be live.
fn end_this_process_with_its_browser_process() -> ! {
    end_this_process_running_no_exit_handler(0)
}
