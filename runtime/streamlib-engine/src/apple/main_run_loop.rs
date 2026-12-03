// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Waiting on the main thread while its run loop runs.
//!
//! macOS frameworks hand some of their work to the main thread: CoreMediaIO
//! applies a change to the machine's cameras there, so a process whose main
//! thread only sleeps never sees a camera that appears after its first look.

use std::time::{Duration, Instant};

use objc2_core_foundation::{CFRunLoop, CFRunLoopRunResult, kCFRunLoopDefaultMode};

/// Wait `interval`: on the main thread, running its run loop meanwhile, so
/// work frameworks handed to it is done; elsewhere, sleeping.
pub fn wait_running_the_main_run_loop(interval: Duration) {
    if !on_the_main_thread() {
        std::thread::sleep(interval);
        return;
    }
    let waited_since = Instant::now();
    // SAFETY: a CoreFoundation-exported constant.
    let default_mode = unsafe { kCFRunLoopDefaultMode };
    let result = CFRunLoop::run_in_mode(default_mode, interval.as_secs_f64(), false);
    // A run loop with nothing to run returns at once; sleep out the rest so
    // the wait never spins.
    if result == CFRunLoopRunResult::Finished {
        std::thread::sleep(interval.saturating_sub(waited_since.elapsed()));
    }
}

/// Do the work frameworks already handed the main thread, without waiting for
/// more; elsewhere nothing.
pub fn run_what_the_main_run_loop_holds() {
    if !on_the_main_thread() {
        return;
    }
    // SAFETY: a CoreFoundation-exported constant.
    let default_mode = unsafe { kCFRunLoopDefaultMode };
    CFRunLoop::run_in_mode(default_mode, 0.0, false);
}

/// Whether the calling thread is the process's main thread.
pub fn on_the_main_thread() -> bool {
    // SAFETY: a plain query of the calling thread.
    unsafe { libc::pthread_main_np() == 1 }
}
