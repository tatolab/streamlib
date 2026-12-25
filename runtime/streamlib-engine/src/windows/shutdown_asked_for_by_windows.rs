// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The ways Windows asks a console program to stop, each escalating the runtime's shutdown while
//! a run loop owns it: Ctrl+C, Ctrl+Break, a closed console, signing out, shutting down and being
//! asked to close, as `taskkill` does.

use std::io;
use std::sync::Mutex;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Console::{
    CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, SetConsoleCtrlHandler,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassW, WM_CLOSE,
    WM_ENDSESSION, WNDCLASSW,
};
use windows_sys::core::{BOOL, PCWSTR, w};

use crate::core::runtime::{
    kill_every_helper_process_group_and_end_the_process_at_once,
    request_the_shutdown_of_every_loaded_project,
};
use crate::core::signals::{
    EXIT_STATUS_OF_A_THIRD_INTERRUPT, a_run_loop_owns_the_shutdown_signals,
    escalate_the_runtime_shutdown_one_step_for_a_delivered_signal,
};

/// What a handler answers for an event it took, so Windows does not end the process on it.
const EVENT_WAS_HANDLED: BOOL = 1;
/// What a handler answers to leave an event to the handler installed before it.
const EVENT_WAS_LEFT_TO_THE_NEXT_HANDLER: BOOL = 0;

/// What the window procedure answers for a message it took.
const MESSAGE_WAS_ANSWERED: LRESULT = 0;

/// How long a graceful shutdown gets before it is forced, once Windows is ending the process.
/// Windows ends it after five seconds whatever it is doing.
const GRACE_BEFORE_THE_SHUTDOWN_IS_FORCED: Duration = Duration::from_secs(3);
/// How long a forced shutdown then gets before the process ends at once.
const GRACE_BEFORE_THE_PROCESS_ENDS_AT_ONCE: Duration = Duration::from_secs(1);

const SESSION_END_WINDOW_CLASS_NAME: PCWSTR = w!("TatolabRuntimeSessionEndListener");

/// Whether this process listens yet. Both listeners stay for the life of the process, because
/// removing the console handler waits for an event it is still handling.
static LISTENING: Mutex<bool> = Mutex::new(false);

/// Hear every way Windows asks this process to stop, from the first call on. While no run loop
/// owns the shutdown, each one keeps the effect it would have had without this.
pub(crate) fn listen_for_the_life_of_the_process() -> io::Result<()> {
    let mut listening = LISTENING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *listening {
        return Ok(());
    }
    listen_for_the_end_of_the_sign_in_session()?;
    // SAFETY: the handler is a function of this executable, which stays loaded for the process's
    // life.
    if unsafe { SetConsoleCtrlHandler(Some(escalate_the_shutdown_for_a_console_event), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    *listening = true;
    Ok(())
}

/// Called by Windows on a thread of its own for each console event. A process that has windows
/// hears signing out through [`listen_for_the_end_of_the_sign_in_session`] and not here.
unsafe extern "system" fn escalate_the_shutdown_for_a_console_event(console_event: u32) -> BOOL {
    if !a_run_loop_owns_the_shutdown_signals() {
        return EVENT_WAS_LEFT_TO_THE_NEXT_HANDLER;
    }
    match console_event {
        CTRL_C_EVENT => {
            escalate_the_runtime_shutdown_one_step_for_a_delivered_signal("Ctrl+C");
            EVENT_WAS_HANDLED
        }
        CTRL_BREAK_EVENT => {
            escalate_the_runtime_shutdown_one_step_for_a_delivered_signal("Ctrl+Break");
            EVENT_WAS_HANDLED
        }
        CTRL_CLOSE_EVENT => shut_down_before_windows_ends_the_process("closed console"),
        _ => EVENT_WAS_LEFT_TO_THE_NEXT_HANDLER,
    }
}

/// Shut down gracefully, then by force, on the thread Windows waits for before it ends the
/// process. The process ends under this call, so it never returns.
fn shut_down_before_windows_ends_the_process(what_windows_asked: &str) -> ! {
    if let Err(failure) = request_the_shutdown_of_every_loaded_project(what_windows_asked) {
        tracing::error!(%failure, "the graceful shutdown could not be requested");
    }
    std::thread::sleep(GRACE_BEFORE_THE_SHUTDOWN_IS_FORCED);
    escalate_the_runtime_shutdown_one_step_for_a_delivered_signal(what_windows_asked);
    std::thread::sleep(GRACE_BEFORE_THE_PROCESS_ENDS_AT_ONCE);
    // Not a further step: a run loop that has returned put the escalation back to none, and
    // the engine may still be tearing down.
    kill_every_helper_process_group_and_end_the_process_at_once(EXIT_STATUS_OF_A_THIRD_INTERRUPT)
}

/// Start the thread that owns a hidden window, which is what Windows tells of signing out and
/// shutting down. A message-only window is told of neither.
fn listen_for_the_end_of_the_sign_in_session() -> io::Result<()> {
    let (window_creation_outcome_sender, window_creation_outcome) = sync_channel(1);
    std::thread::Builder::new()
        .name("sign-in-session-end".to_string())
        .spawn(move || own_the_session_end_window(&window_creation_outcome_sender))?;
    window_creation_outcome
        .recv()
        .map_err(|_window_thread_ended| {
            io::Error::other("the thread that hears signing out ended")
        })?
}

fn own_the_session_end_window(window_creation_outcome: &SyncSender<io::Result<()>>) {
    let window_created = create_the_session_end_window();
    let has_a_window = window_created.is_ok();
    if window_creation_outcome.send(window_created).is_err() || !has_a_window {
        return;
    }
    // SAFETY: `message` is written by `GetMessageW` before it is dispatched, on the thread that
    // owns the window. A failure reads as -1 and ends the loop, as `WM_QUIT` does.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

fn create_the_session_end_window() -> io::Result<()> {
    // SAFETY: the class name is a static string, the window procedure is a function of this
    // executable, and every pointer left null is optional.
    unsafe {
        let this_executable = GetModuleHandleW(std::ptr::null());
        let window_class = WNDCLASSW {
            lpfnWndProc: Some(answer_a_message_to_the_session_end_window),
            hInstance: this_executable,
            lpszClassName: SESSION_END_WINDOW_CLASS_NAME,
            ..std::mem::zeroed()
        };
        if RegisterClassW(&window_class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let window = CreateWindowExW(
            0,
            SESSION_END_WINDOW_CLASS_NAME,
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            this_executable,
            std::ptr::null(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

unsafe extern "system" fn answer_a_message_to_the_session_end_window(
    window: HWND,
    message: u32,
    message_word: WPARAM,
    message_long: LPARAM,
) -> LRESULT {
    let the_session_is_ending = message == WM_ENDSESSION && message_word != 0;
    if the_session_is_ending && a_run_loop_owns_the_shutdown_signals() {
        shut_down_before_windows_ends_the_process("end of the sign-in session");
    }
    // Left to Windows, this destroys the window, and signing out would no longer be heard.
    if message == WM_CLOSE {
        if a_run_loop_owns_the_shutdown_signals() {
            escalate_the_runtime_shutdown_one_step_for_a_delivered_signal("asked to close");
        }
        return MESSAGE_WAS_ANSWERED;
    }
    // SAFETY: these are the arguments Windows called this procedure with.
    unsafe { DefWindowProcW(window, message, message_word, message_long) }
}
