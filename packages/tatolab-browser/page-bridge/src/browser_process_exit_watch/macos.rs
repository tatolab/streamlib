// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::end_this_process_with_its_browser_process;

pub(super) fn arm_the_browser_process_exit_watch(browser_process_pid: libc::pid_t) {
    // SAFETY: kqueue takes nothing and returns a descriptor or -1.
    let exit_queue = unsafe { libc::kqueue() };
    if exit_queue < 0 {
        end_this_process_with_its_browser_process();
    }
    let browser_process_exit = libc::kevent {
        ident: browser_process_pid as libc::uintptr_t,
        filter: libc::EVFILT_PROC,
        flags: libc::EV_ADD | libc::EV_ONESHOT,
        fflags: libc::NOTE_EXIT,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    // SAFETY: one change is registered from a live kevent and none is read.
    let registered = unsafe {
        libc::kevent(
            exit_queue,
            &browser_process_exit,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    if registered < 0 {
        end_this_process_with_its_browser_process();
    }
    std::thread::Builder::new()
        .name("tatolab-browser-process-exit-watch".to_string())
        .spawn(move || {
            let mut fired = std::mem::MaybeUninit::<libc::kevent>::zeroed();
            loop {
                // SAFETY: waits for one event into storage it owns, with no
                // timeout.
                let received = unsafe {
                    libc::kevent(
                        exit_queue,
                        std::ptr::null(),
                        0,
                        fired.as_mut_ptr(),
                        1,
                        std::ptr::null(),
                    )
                };
                if received > 0
                    || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR)
                {
                    end_this_process_with_its_browser_process();
                }
            }
        })
        .unwrap_or_else(|_| end_this_process_with_its_browser_process());
}
