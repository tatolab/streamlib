// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The console's Ctrl-C, Ctrl-Break and close, routed as Unix routes its stop signals.

use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, PoisonError};

use windows_sys::Win32::System::Console::{
    CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, SetConsoleCtrlHandler,
};
use windows_sys::core::BOOL;

use super::INTERRUPT_DELIVERED_DURING_THE_READ;

/// What a handler answers for an event it took, so Windows does not end the process on it.
const EVENT_WAS_HANDLED: BOOL = 1;
/// What a handler answers to leave an event to Windows' own handling.
const EVENT_WAS_LEFT_TO_WINDOWS: BOOL = 0;

static ON_STOP_DELIVERED: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);

/// Hand each Ctrl-C, Ctrl-Break and console close to `on_stop_delivered`, on the thread Windows
/// starts for it. Windows ends the process once a close's handler returns, whatever it answers.
pub(crate) fn listen_for_the_stops_that_end_a_following_verb(
    on_stop_delivered: impl Fn() + Send + 'static,
) -> io::Result<()> {
    *ON_STOP_DELIVERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(Box::new(on_stop_delivered));
    install_console_control_handler(hand_the_stop_to_its_listener)
}

/// Route Ctrl-C and Ctrl-Break to the flag
/// [`super::an_interrupt_was_delivered_during_the_read`] reads.
pub(crate) fn end_the_read_on_interrupt() -> io::Result<()> {
    install_console_control_handler(record_interrupt_delivered_during_the_read)
}

fn install_console_control_handler(
    console_control_handler: unsafe extern "system" fn(u32) -> BOOL,
) -> io::Result<()> {
    // SAFETY: the handler is a function of this executable, which stays loaded for the process's
    // life.
    if unsafe { SetConsoleCtrlHandler(Some(console_control_handler), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe extern "system" fn hand_the_stop_to_its_listener(console_control_event: u32) -> BOOL {
    if !matches!(
        console_control_event,
        CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT
    ) {
        return EVENT_WAS_LEFT_TO_WINDOWS;
    }
    if let Some(on_stop_delivered) = &*ON_STOP_DELIVERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
    {
        on_stop_delivered();
    }
    EVENT_WAS_HANDLED
}

unsafe extern "system" fn record_interrupt_delivered_during_the_read(
    console_control_event: u32,
) -> BOOL {
    if !matches!(console_control_event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        return EVENT_WAS_LEFT_TO_WINDOWS;
    }
    INTERRUPT_DELIVERED_DURING_THE_READ.store(true, Ordering::SeqCst);
    EVENT_WAS_HANDLED
}
