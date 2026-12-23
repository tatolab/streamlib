// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whether the X display this process was given takes a connection: Chromium
//! exits where it is told to use one that does not.

use std::ffi::{CStr, c_char, c_int, c_void};

type XOpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type XCloseDisplay = unsafe extern "C" fn(*mut c_void) -> c_int;

/// Whether `display_name`, or the display `DISPLAY` names where it is `None`,
/// takes a connection from this process, with the cookie `XAUTHORITY` names.
///
/// Xlib is asked, since it finds the display and its cookie as Chromium does.
pub fn the_x_display_takes_a_connection(display_name: Option<&CStr>) -> bool {
    // SAFETY: loading Xlib runs no code but its own initializers.
    let xlib = unsafe { libc::dlopen(c"libX11.so.6".as_ptr(), libc::RTLD_NOW) };
    if xlib.is_null() {
        return false;
    }
    // SAFETY: `xlib` is a loaded library, and stays loaded.
    let (open, close) = unsafe {
        (
            libc::dlsym(xlib, c"XOpenDisplay".as_ptr()),
            libc::dlsym(xlib, c"XCloseDisplay".as_ptr()),
        )
    };
    if open.is_null() || close.is_null() {
        return false;
    }
    // SAFETY: Xlib declares both functions with these signatures.
    let (open, close) = unsafe {
        (
            std::mem::transmute::<*mut c_void, XOpenDisplay>(open),
            std::mem::transmute::<*mut c_void, XCloseDisplay>(close),
        )
    };
    // SAFETY: the name is null or a string that outlives the call, and a
    // display that opened is closed once.
    unsafe {
        let display = open(display_name.map_or(std::ptr::null(), CStr::as_ptr));
        if display.is_null() {
            return false;
        }
        close(display);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_display_no_server_listens_on_takes_no_connection() {
        assert!(!the_x_display_takes_a_connection(Some(c":4093")));
    }

    #[test]
    #[ignore = "needs an X server; run by hand with DISPLAY set"]
    fn the_display_of_this_session_takes_a_connection() {
        assert!(the_x_display_takes_a_connection(None));
    }
}
