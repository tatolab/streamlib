// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A crash as a fatal signal: the handlers that pin it, and the record's file
//! as async-signal-safe calls take it.

use std::cell::Cell;
use std::ffi::CString;
use std::fs::File;
use std::os::fd::IntoRawFd as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::OnceLock;

use super::{ProjectThisThreadWorksFor, pin_a_fatal_fault_on_the_crashing_threads_project};

/// A path as `unlink` takes it.
pub(super) type PathASystemCallTakes = CString;

pub(super) fn the_path_as_a_system_call_takes_it(
    path: &Path,
) -> Result<PathASystemCallTakes, std::ffi::NulError> {
    CString::new(path.as_os_str().as_bytes())
}

/// Create the record at `record_path`, its owner's alone, to append to.
pub(super) fn create_the_record_file(record_path: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .mode(RUN_IN_PROGRESS_RECORD_FILE_MODE)
        .open(record_path)
}

pub(super) fn the_open_file_as_the_system_names_it(file: File) -> isize {
    file.into_raw_fd() as isize
}

/// Async-signal-safe.
pub(super) fn write_to_the_open_file(open_file: isize, bytes: &[u8]) {
    // SAFETY: `write` is async-signal-safe and reads `bytes`, which outlive it.
    unsafe { libc::write(open_file as libc::c_int, bytes.as_ptr().cast(), bytes.len()) };
}

/// Close a file only this run's record holds. Async-signal-safe.
pub(super) fn close_the_open_file(open_file: isize) {
    // SAFETY: the descriptor is the record's alone, and is closed once.
    unsafe { libc::close(open_file as libc::c_int) };
}

/// Async-signal-safe.
pub(super) fn remove_the_file(path: &PathASystemCallTakes) {
    // SAFETY: `unlink` is async-signal-safe and reads a NUL-terminated path.
    unsafe { libc::unlink(path.as_ptr()) };
}

pub(super) fn sync_the_directory_of(record_path: &Path) {
    if let Some(record_directory) = record_path.parent()
        && let Ok(record_directory) = File::open(record_directory)
    {
        let _ = record_directory.sync_all();
    }
}

/// Make the key each thread's project is held under, before a handler reads it.
pub(super) fn make_room_for_the_project_each_thread_works_for() {
    the_project_this_thread_works_for_key();
}

/// The fatal signals a crash is pinned on, each with the cause a record line
/// names it by.
const FATAL_SIGNALS_PINNED_ON_A_PROJECT: [(libc::c_int, &str); 5] = [
    (libc::SIGSEGV, "SIGSEGV"),
    (libc::SIGBUS, "SIGBUS"),
    (libc::SIGILL, "SIGILL"),
    (libc::SIGABRT, "SIGABRT"),
    (libc::SIGFPE, "SIGFPE"),
];

/// The lowest `si_code` a sender outside the kernel's fault path uses on
/// Apple's floors (`SI_USER` is `0x10001`); Linux's are zero or negative.
const LOWEST_SI_CODE_OF_A_SIGNAL_SENT_RATHER_THAN_RAISED_BY_A_FAULT: libc::c_int = 0x10000;

/// The mode the run-in-progress record is written at: its owner's alone.
pub(super) const RUN_IN_PROGRESS_RECORD_FILE_MODE: u32 = 0o600;

/// The key whose per-thread value is the thread's own slot holding the project
/// it works for, allocated at the thread's first mark and freed at its exit.
/// A key, not a thread-local: a handler reading a thread-local on a thread
/// that never touched it allocates on Apple's floors, and a key's read never
/// does.
static PROJECT_THIS_THREAD_WORKS_FOR_KEY: OnceLock<Option<libc::pthread_key_t>> = OnceLock::new();

/// One thread's slot, as its key's value points at it.
type ProjectSlotOfOneThread = Cell<ProjectThisThreadWorksFor>;

extern "C" fn free_the_project_slot_of_an_exiting_thread(project_slot: *mut libc::c_void) {
    // SAFETY: the key's only values are boxes
    // `mark_this_thread_as_working_for` leaked, and the key's value is cleared before this runs.
    drop(unsafe { Box::from_raw(project_slot.cast::<ProjectSlotOfOneThread>()) });
}

fn the_project_this_thread_works_for_key() -> Option<libc::pthread_key_t> {
    *PROJECT_THIS_THREAD_WORKS_FOR_KEY.get_or_init(|| {
        let mut key: libc::pthread_key_t = 0;
        // SAFETY: `key` is a valid out-parameter, and the destructor frees
        // the boxes the key's values are.
        match unsafe {
            libc::pthread_key_create(&mut key, Some(free_the_project_slot_of_an_exiting_thread))
        } {
            0 => Some(key),
            error_code => {
                tracing::warn!(
                    "no thread key for the project a thread works for could be made, so a crash \
                     is pinned on no project: {}",
                    std::io::Error::from_raw_os_error(error_code)
                );
                None
            }
        }
    })
}

/// Mark the calling thread as working for `project` until it is marked again,
/// returning what it worked for before.
pub(crate) fn mark_this_thread_as_working_for(
    project: ProjectThisThreadWorksFor,
) -> ProjectThisThreadWorksFor {
    let Some(key) = the_project_this_thread_works_for_key() else {
        return ProjectThisThreadWorksFor::NONE;
    };
    // SAFETY: the key's values are boxes this thread leaked into it, freed
    // only by the key's destructor at the thread's exit.
    unsafe {
        let mut project_slot = libc::pthread_getspecific(key).cast::<ProjectSlotOfOneThread>();
        if project_slot.is_null() {
            project_slot = Box::into_raw(Box::new(Cell::new(ProjectThisThreadWorksFor::NONE)));
            if libc::pthread_setspecific(key, project_slot.cast()) != 0 {
                drop(Box::from_raw(project_slot));
                return ProjectThisThreadWorksFor::NONE;
            }
        }
        (*project_slot).replace(project)
    }
}

/// The project the calling thread works for. Async-signal-safe.
pub(super) fn the_project_this_thread_works_for() -> ProjectThisThreadWorksFor {
    let Some(Some(key)) = PROJECT_THIS_THREAD_WORKS_FOR_KEY.get() else {
        return ProjectThisThreadWorksFor::NONE;
    };
    // SAFETY: a non-null value is this thread's own slot, live until its exit.
    unsafe {
        libc::pthread_getspecific(*key)
            .cast::<ProjectSlotOfOneThread>()
            .as_ref()
            .map_or(ProjectThisThreadWorksFor::NONE, Cell::get)
    }
}

/// The dispositions the crash handlers displaced, in the order of
/// [`FATAL_SIGNALS_PINNED_ON_A_PROJECT`].
static DISPOSITIONS_THE_CRASH_HANDLERS_DISPLACED: OnceLock<
    [libc::sigaction; FATAL_SIGNALS_PINNED_ON_A_PROJECT.len()],
> = OnceLock::new();

/// Install a handler for each fatal signal, on the alternate stack.
pub(super) fn install_the_fatal_fault_handlers() {
    // SAFETY: a zeroed `sigaction` is a valid out-parameter.
    let displaced = unsafe {
        let mut displaced: [libc::sigaction; FATAL_SIGNALS_PINNED_ON_A_PROJECT.len()] =
            std::mem::zeroed();
        for (slot, (signal, _)) in displaced.iter_mut().zip(FATAL_SIGNALS_PINNED_ON_A_PROJECT) {
            libc::sigaction(signal, std::ptr::null(), slot);
        }
        displaced
    };
    let _ = DISPOSITIONS_THE_CRASH_HANDLERS_DISPLACED.set(displaced);
    for (signal, signal_name) in FATAL_SIGNALS_PINNED_ON_A_PROJECT {
        // SAFETY: a zeroed `sigaction` with its handler, flags and an empty
        // mask set is a valid disposition; the handler is an `extern "C"`
        // function of the three-argument shape `SA_SIGINFO` calls.
        let installed = unsafe {
            let mut crash_handler: libc::sigaction = std::mem::zeroed();
            crash_handler.sa_sigaction =
                pin_the_crash_on_the_threads_project_then_hand_the_signal_on as *const () as usize;
            crash_handler.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigemptyset(&mut crash_handler.sa_mask);
            libc::sigaction(signal, &crash_handler, std::ptr::null_mut())
        };
        if installed != 0 {
            tracing::warn!(
                "the runtime's crash handler for {signal_name} was not installed, so a crash on \
                 it is pinned on no project: {}",
                std::io::Error::last_os_error()
            );
        }
    }
}

extern "C" fn pin_the_crash_on_the_threads_project_then_hand_the_signal_on(
    signal: libc::c_int,
    signal_information: *mut libc::siginfo_t,
    signal_context: *mut libc::c_void,
) {
    let signal_name = FATAL_SIGNALS_PINNED_ON_A_PROJECT
        .iter()
        .find(|(pinned, _)| *pinned == signal)
        .map_or("a fatal signal", |(_, signal_name)| signal_name);
    pin_a_fatal_fault_on_the_crashing_threads_project(signal_name);
    hand_the_signal_on(signal, signal_information, signal_context);
}

/// Hand a fault-class signal to the disposition displaced first — Rust's own
/// handler reports a stack overflow — then end the process on the signal it
/// took under the default disposition, whether the displaced handler returned
/// or the signal was never a fault.
fn hand_the_signal_on(
    signal: libc::c_int,
    signal_information: *mut libc::siginfo_t,
    signal_context: *mut libc::c_void,
) {
    let displaced = DISPOSITIONS_THE_CRASH_HANDLERS_DISPLACED
        .get()
        .and_then(|displaced| {
            FATAL_SIGNALS_PINNED_ON_A_PROJECT
                .iter()
                .position(|(pinned, _)| *pinned == signal)
                .map(|position| displaced[position])
        });
    // SAFETY: the kernel hands a valid `siginfo_t` to an `SA_SIGINFO` handler.
    let si_code =
        unsafe { signal_information.as_ref() }.map_or(0, |information| information.si_code);
    // Apple's kernel reports a raised SIGSEGV with a fault's code, so this
    // only chooses whether the displaced handler sees the signal first.
    let raised_by_a_fault = signal != libc::SIGABRT
        && si_code > 0
        && si_code < LOWEST_SI_CODE_OF_A_SIGNAL_SENT_RATHER_THAN_RAISED_BY_A_FAULT;
    // SAFETY: `sigaction` and `raise` are async-signal-safe; a displaced
    // handler is called with the arguments its flags say it takes.
    unsafe {
        if let Some(displaced) = displaced
            && raised_by_a_fault
            && displaced.sa_sigaction != libc::SIG_DFL
            && displaced.sa_sigaction != libc::SIG_IGN
        {
            libc::sigaction(signal, &displaced, std::ptr::null_mut());
            if displaced.sa_flags & libc::SA_SIGINFO != 0 {
                let displaced_handler: extern "C" fn(
                    libc::c_int,
                    *mut libc::siginfo_t,
                    *mut libc::c_void,
                ) = std::mem::transmute(displaced.sa_sigaction);
                displaced_handler(signal, signal_information, signal_context);
            } else {
                let displaced_handler: extern "C" fn(libc::c_int) =
                    std::mem::transmute(displaced.sa_sigaction);
                displaced_handler(signal);
            }
        }
        let mut default_disposition: libc::sigaction = std::mem::zeroed();
        default_disposition.sa_sigaction = libc::SIG_DFL;
        libc::sigemptyset(&mut default_disposition.sa_mask);
        libc::sigaction(signal, &default_disposition, std::ptr::null_mut());
        // Blocked while this handler runs, so delivered on its return.
        libc::raise(signal);
    }
}
