// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Pinning a crash of the runtime on the project whose thread crashed it.
//!
//! Failure isolation: a
//! thread working for a project carries the project's id; handlers for the
//! fatal signals on the alternate stack, a hook on a panic that ends the
//! process, and the ends past a watchdog each append the crashing thread's
//! project to the run-in-progress record — a file opened at the runtime's start
//! and removed at its clean end. A start that finds the record reads it as the
//! last run's crash.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{CString, c_char};
use std::os::fd::IntoRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};
use std::sync::{Once, OnceLock};

use crate::core::runtime::projects_loaded_in_this_runtime::loaded_project::what_a_panic_said;
use crate::core::runtime::projects_loaded_in_this_runtime::project_location_and_id::PROJECT_ID_MAXIMUM_LENGTH;
use crate::core::{Error, Result};

/// The longest project id a thread carries for its crash: every id whole, its
/// hash included, so a crash count finds the project by its exact id.
const LONGEST_PROJECT_ID_A_THREAD_CARRIES_FOR_ITS_CRASH: usize = PROJECT_ID_MAXIMUM_LENGTH;

/// The longest line one crash appends to the run-in-progress record.
const LONGEST_RUN_IN_PROGRESS_RECORD_LINE: usize = 512;

/// The mode the run-in-progress record is written at: its owner's alone.
const RUN_IN_PROGRESS_RECORD_FILE_MODE: u32 = 0o600;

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

/// How many of the latest panics the hook keeps for a panic that escapes the
/// main thread to be matched against.
const LATEST_PANICS_KEPT_FOR_AN_ESCAPE_TO_MATCH: usize = 16;

/// The file descriptor slot's value while a run's record is being begun.
const RUN_IN_PROGRESS_RECORD_BEING_BEGUN: libc::c_int = -2;

/// The project a thread works for, by its id, held where a fatal-signal
/// handler can read it without allocating or locking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProjectThisThreadWorksFor {
    project_id_bytes: [u8; LONGEST_PROJECT_ID_A_THREAD_CARRIES_FOR_ITS_CRASH],
    project_id_length: u8,
}

impl ProjectThisThreadWorksFor {
    /// No project: a thread a crash on implicates none.
    pub(crate) const NONE: Self = Self {
        project_id_bytes: [0; LONGEST_PROJECT_ID_A_THREAD_CARRIES_FOR_ITS_CRASH],
        project_id_length: 0,
    };

    /// The project `project_id` names, cut at the longest id a thread
    /// carries.
    pub(crate) fn of_the_project_id(project_id: &str) -> Self {
        let mut project = Self::NONE;
        let carried = project_id
            .len()
            .min(LONGEST_PROJECT_ID_A_THREAD_CARRIES_FOR_ITS_CRASH);
        project.project_id_bytes[..carried].copy_from_slice(&project_id.as_bytes()[..carried]);
        project.project_id_length = carried as u8;
        project
    }

    fn project_id_bytes(&self) -> &[u8] {
        &self.project_id_bytes[..usize::from(self.project_id_length)]
    }

    fn is_none(&self) -> bool {
        self.project_id_length == 0
    }
}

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
fn the_project_this_thread_works_for() -> ProjectThisThreadWorksFor {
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

thread_local! {
    // Read by a handler only while this thread unwinds, after the hook has
    // touched it on this thread.
    static PROJECT_THIS_THREAD_WORKED_FOR_AT_ITS_LAST_PANIC: Cell<ProjectThisThreadWorksFor> =
        const { Cell::new(ProjectThisThreadWorksFor::NONE) };
}

/// The run-in-progress record's open file, `-1` while no run records.
static RUN_IN_PROGRESS_RECORD_FILE_DESCRIPTOR: AtomicI32 = AtomicI32::new(-1);

/// The run-in-progress record's path while a run records, for an end that
/// cannot return to remove it; owned by the run that set it.
static RUN_IN_PROGRESS_RECORD_PATH: AtomicPtr<c_char> = AtomicPtr::new(std::ptr::null_mut());

/// The latest panics, newest last, for a panic that escapes the main thread.
static LATEST_PANICS: parking_lot::Mutex<VecDeque<PanicOfAThread>> =
    parking_lot::Mutex::new(VecDeque::new());

/// One panic as the hook saw it.
#[derive(Debug, Clone)]
struct PanicOfAThread {
    thread: std::thread::ThreadId,
    project: ProjectThisThreadWorksFor,
    what_it_said: String,
    location: String,
}

/// The run of the runtime in progress, recorded in a file the runtime removes
/// at its clean end; a crash leaves it behind, naming every project it was
/// pinned on.
///
/// Dropped without an end while no panic unwinds — a start refused before it
/// counted the previous run's crash — it puts that crash back for the next
/// start to count, and otherwise ends cleanly.
#[derive(Debug)]
#[must_use = "a run's record is ended cleanly, or left by a crash"]
pub struct RuntimeRunInProgressRecord {
    record_path: PathBuf,
    previous_runs_record_until_it_is_counted: Option<Vec<u8>>,
    ended: bool,
}

/// How the runtime's previous run ended, as its start reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HowThePreviousRuntimeRunEnded {
    /// It reached its clean end — a signal stopped it, or its owner — or there
    /// was none.
    Cleanly,
    /// It crashed.
    Crashed(CrashOfThePreviousRuntimeRun),
}

impl HowThePreviousRuntimeRunEnded {
    /// The crash, `None` for a clean end.
    pub fn crash(&self) -> Option<&CrashOfThePreviousRuntimeRun> {
        match self {
            Self::Cleanly => None,
            Self::Crashed(crash) => Some(crash),
        }
    }
}

/// What the previous run's crash was pinned on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrashOfThePreviousRuntimeRun {
    /// Each project the crash was pinned on, by its id, with the first
    /// cause pinned on it.
    pub causes_by_implicated_project: BTreeMap<String, String>,
    /// Each cause pinned on a thread no project owns. With none here and no
    /// project implicated, the run ended with no line written: a `SIGKILL`, or
    /// an out-of-memory kill.
    pub causes_on_threads_no_project_owns: Vec<String>,
}

impl RuntimeRunInProgressRecord {
    /// Read how the previous run ended from the record at `record_path`, then
    /// begin this run's record there and install the handlers that append to
    /// it. One run records at a time in a process.
    pub fn begin_this_run_reading_the_previous(
        record_path: &Path,
    ) -> Result<(Self, HowThePreviousRuntimeRunEnded)> {
        if RUN_IN_PROGRESS_RECORD_FILE_DESCRIPTOR
            .compare_exchange(
                -1,
                RUN_IN_PROGRESS_RECORD_BEING_BEGUN,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_err()
        {
            return Err(Error::Configuration(format!(
                "a run of the runtime is already recorded in this process; {} was not begun",
                record_path.display()
            )));
        }
        match Self::begin_with_the_slot_claimed(record_path) {
            Ok(begun) => Ok(begun),
            Err(refusal) => {
                RUN_IN_PROGRESS_RECORD_FILE_DESCRIPTOR.store(-1, Ordering::SeqCst);
                Err(refusal)
            }
        }
    }

    fn begin_with_the_slot_claimed(
        record_path: &Path,
    ) -> Result<(Self, HowThePreviousRuntimeRunEnded)> {
        let refuse = |what_failed: String| {
            Error::Runtime(format!(
                "the runtime's run-in-progress record {} {what_failed}",
                record_path.display()
            ))
        };
        let record_path_for_an_end_that_cannot_return =
            CString::new(record_path.as_os_str().as_bytes())
                .map_err(|holds_a_nul| refuse(format!("cannot be named: {holds_a_nul}")))?;
        let previous_runs_record = match std::fs::read(record_path) {
            Ok(record_bytes) => Some(record_bytes),
            Err(not_read) if not_read.kind() == std::io::ErrorKind::NotFound => None,
            Err(not_read) => return Err(refuse(format!("cannot be read: {not_read}"))),
        };
        if previous_runs_record.is_some() {
            std::fs::remove_file(record_path)
                .map_err(|not_removed| refuse(format!("cannot be replaced: {not_removed}")))?;
        }
        let record_file = std::fs::OpenOptions::new()
            .append(true)
            .create_new(true)
            .mode(RUN_IN_PROGRESS_RECORD_FILE_MODE)
            .open(record_path)
            .map_err(|not_created| {
                if let Some(previous_runs_record) = &previous_runs_record {
                    let _ = std::fs::write(record_path, previous_runs_record);
                }
                refuse(format!("cannot be created: {not_created}"))
            })?;
        sync_the_directory_of(record_path);
        RUN_IN_PROGRESS_RECORD_PATH.store(
            record_path_for_an_end_that_cannot_return.into_raw(),
            Ordering::SeqCst,
        );
        RUN_IN_PROGRESS_RECORD_FILE_DESCRIPTOR.store(record_file.into_raw_fd(), Ordering::SeqCst);
        install_the_crash_handlers_once();
        let how_the_previous_run_ended = match &previous_runs_record {
            Some(record_bytes) => HowThePreviousRuntimeRunEnded::Crashed(
                CrashOfThePreviousRuntimeRun::read_from(record_bytes),
            ),
            None => HowThePreviousRuntimeRunEnded::Cleanly,
        };
        Ok((
            Self {
                record_path: record_path.to_path_buf(),
                previous_runs_record_until_it_is_counted: previous_runs_record,
                ended: false,
            },
            how_the_previous_run_ended,
        ))
    }

    /// Say the previous run's end is counted against the recorded projects, so
    /// this run's end no longer puts it back.
    pub fn mark_the_previous_runs_end_counted(&mut self) {
        self.previous_runs_record_until_it_is_counted = None;
    }

    /// End this run cleanly: its record is removed, so the next start reads
    /// no crash.
    pub fn end_this_run_cleanly(mut self) {
        self.end_cleanly();
    }

    fn end_cleanly(&mut self) {
        self.ended = true;
        stop_recording_this_run();
        if let Err(not_removed) = std::fs::remove_file(&self.record_path) {
            tracing::error!(
                "the runtime's run-in-progress record {} was not removed at its clean end, so \
                 its next start reads a crash: {not_removed}",
                self.record_path.display()
            );
        }
    }

    /// Put the previous run's record back in place of this run's, for the
    /// next start to count.
    fn end_putting_back_the_previous_runs_crash(&mut self, previous_runs_record: &[u8]) {
        self.ended = true;
        stop_recording_this_run();
        if let Err(not_written) = std::fs::write(&self.record_path, previous_runs_record) {
            tracing::error!(
                "the runtime's previous crash was not put back in {}, so its next start does not \
                 count it: {not_written}",
                self.record_path.display()
            );
        }
    }
}

impl Drop for RuntimeRunInProgressRecord {
    fn drop(&mut self) {
        if self.ended || std::thread::panicking() {
            return;
        }
        match self.previous_runs_record_until_it_is_counted.take() {
            Some(previous_runs_record) => {
                self.end_putting_back_the_previous_runs_crash(&previous_runs_record)
            }
            None => self.end_cleanly(),
        }
    }
}

impl CrashOfThePreviousRuntimeRun {
    /// The crash a record's lines describe: `<project>\t<cause>`, the project
    /// empty for a thread no project owns. A line of any other shape is skipped.
    fn read_from(record_bytes: &[u8]) -> Self {
        let mut crash = Self::default();
        for line in String::from_utf8_lossy(record_bytes).lines() {
            let Some((project_id, cause)) = line.split_once('\t') else {
                continue;
            };
            if project_id.is_empty() {
                crash
                    .causes_on_threads_no_project_owns
                    .push(cause.to_string());
            } else {
                crash
                    .causes_by_implicated_project
                    .entry(project_id.to_string())
                    .or_insert_with(|| cause.to_string());
            }
        }
        crash
    }

    /// Whether the run ended with no line written.
    pub fn left_no_trace(&self) -> bool {
        self.causes_by_implicated_project.is_empty()
            && self.causes_on_threads_no_project_owns.is_empty()
    }
}

/// Append a line pinning the runtime's crash on each of `project_ids`.
pub(crate) fn pin_the_runtimes_crash_on_each_project(project_ids: &[String], cause: &str) {
    let cause = a_cause_fit_for_one_record_line(cause);
    for project_id in project_ids {
        append_a_crash_line(
            ProjectThisThreadWorksFor::of_the_project_id(project_id).project_id_bytes(),
            &[cause.as_bytes()],
        );
    }
}

/// Append a line pinning the runtime's crash on no project.
pub(crate) fn pin_the_runtimes_crash_on_no_project(cause: &str) {
    append_a_crash_line(b"", &[a_cause_fit_for_one_record_line(cause).as_bytes()]);
}

/// Pin the runtime's crash on the project whose thread raised the panic that
/// escaped the main thread with `escaped_panic_payload` — the latest panic
/// the hook saw that said the same, on the calling thread first, then on any
/// thread for a panic resumed from another — or on no project when the hook
/// saw none.
pub fn pin_the_runtimes_crash_on_the_panic_that_escaped_the_main_thread(
    escaped_panic_payload: &(dyn std::any::Any + Send),
) {
    let what_it_said = what_a_panic_said(escaped_panic_payload);
    let this_thread = std::thread::current().id();
    let the_hooks_panic = {
        let latest_panics = LATEST_PANICS.lock();
        let saying_the_same = || {
            latest_panics
                .iter()
                .rev()
                .filter(|panic| panic.what_it_said == what_it_said)
        };
        saying_the_same()
            .find(|panic| panic.thread == this_thread)
            .or_else(|| saying_the_same().next())
            .cloned()
    };
    let (project, location) = the_hooks_panic
        .map_or((ProjectThisThreadWorksFor::NONE, String::new()), |panic| {
            (panic.project, panic.location)
        });
    let cause = a_cause_fit_for_one_record_line(&format!(
        "a panic that escaped the main thread: {what_it_said}{location}"
    ));
    append_a_crash_line(project.project_id_bytes(), &[cause.as_bytes()]);
}

/// Remove the run-in-progress record as the owner ends the process at once —
/// the third interrupt — which is a stop, not a crash. Async-signal-safe.
pub(crate) fn end_the_run_in_progress_record_as_the_owner_ends_the_process() {
    let record_file_descriptor = RUN_IN_PROGRESS_RECORD_FILE_DESCRIPTOR.swap(-1, Ordering::SeqCst);
    if record_file_descriptor < 0 {
        return;
    }
    let record_path = RUN_IN_PROGRESS_RECORD_PATH.swap(std::ptr::null_mut(), Ordering::SeqCst);
    // SAFETY: `close` and `unlink` are async-signal-safe; the descriptor was
    // this run's, and the path a NUL-terminated string it set, left to the
    // process's end.
    unsafe {
        libc::close(record_file_descriptor);
        if !record_path.is_null() {
            libc::unlink(record_path);
        }
    }
}

/// Close this run's record and let go of its path, so no handler appends to
/// it again.
fn stop_recording_this_run() {
    let record_file_descriptor = RUN_IN_PROGRESS_RECORD_FILE_DESCRIPTOR.swap(-1, Ordering::SeqCst);
    if record_file_descriptor >= 0 {
        // SAFETY: the descriptor was this run's alone, and is closed once.
        unsafe { libc::close(record_file_descriptor) };
    }
    let record_path = RUN_IN_PROGRESS_RECORD_PATH.swap(std::ptr::null_mut(), Ordering::SeqCst);
    if !record_path.is_null() {
        // SAFETY: the pointer came from `CString::into_raw` and is reclaimed once.
        drop(unsafe { CString::from_raw(record_path) });
    }
}

fn sync_the_directory_of(record_path: &Path) {
    if let Some(record_directory) = record_path.parent()
        && let Ok(record_directory) = std::fs::File::open(record_directory)
    {
        let _ = record_directory.sync_all();
    }
}

/// `cause` with every tab and line break a space, so it stays one field of
/// one line.
fn a_cause_fit_for_one_record_line(cause: &str) -> String {
    cause
        .chars()
        .map(|character| match character {
            '\t' | '\n' | '\r' => ' ',
            other => other,
        })
        .collect()
}

/// Append `<project>\t<cause parts>\n` to the run-in-progress record, cut to
/// fit one line. Async-signal-safe: no allocation, no lock, one `write`.
fn append_a_crash_line(project_id: &[u8], cause_parts: &[&[u8]]) {
    let record_file_descriptor = RUN_IN_PROGRESS_RECORD_FILE_DESCRIPTOR.load(Ordering::SeqCst);
    if record_file_descriptor < 0 {
        return;
    }
    let mut line = [0u8; LONGEST_RUN_IN_PROGRESS_RECORD_LINE];
    let mut line_length = 0;
    for part in [project_id, b"\t".as_slice()].iter().chain(cause_parts) {
        let room_before_the_line_break = LONGEST_RUN_IN_PROGRESS_RECORD_LINE - 1 - line_length;
        let copied = part.len().min(room_before_the_line_break);
        line[line_length..line_length + copied].copy_from_slice(&part[..copied]);
        line_length += copied;
    }
    line[line_length] = b'\n';
    line_length += 1;
    // SAFETY: `write` is async-signal-safe and reads `line_length` bytes this
    // frame owns; a short or failed write leaves a line the reader skips.
    unsafe { libc::write(record_file_descriptor, line.as_ptr().cast(), line_length) };
}

/// The dispositions the crash handlers displaced, in the order of
/// [`FATAL_SIGNALS_PINNED_ON_A_PROJECT`].
static DISPOSITIONS_THE_CRASH_HANDLERS_DISPLACED: OnceLock<
    [libc::sigaction; FATAL_SIGNALS_PINNED_ON_A_PROJECT.len()],
> = OnceLock::new();

/// Install the fatal-signal handlers and the panic hook, once per process.
fn install_the_crash_handlers_once() {
    static CRASH_HANDLERS_INSTALLED_ONCE_PER_PROCESS: Once = Once::new();
    CRASH_HANDLERS_INSTALLED_ONCE_PER_PROCESS.call_once(|| {
        the_project_this_thread_works_for_key();
        install_the_panic_hook();
        install_the_fatal_signal_handlers();
    });
}

fn install_the_fatal_signal_handlers() {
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
    let a_panic_is_unwinding = std::thread::panicking();
    let mut project = the_project_this_thread_works_for();
    if project.is_none() && a_panic_is_unwinding {
        project = PROJECT_THIS_THREAD_WORKED_FOR_AT_ITS_LAST_PANIC
            .try_with(Cell::get)
            .unwrap_or(ProjectThisThreadWorksFor::NONE);
    }
    let signal_name = FATAL_SIGNALS_PINNED_ON_A_PROJECT
        .iter()
        .find(|(pinned, _)| *pinned == signal)
        .map_or("a fatal signal", |(_, signal_name)| signal_name);
    let while_a_panic_unwound: &[u8] = if a_panic_is_unwinding {
        b" while a panic unwound"
    } else {
        b""
    };
    append_a_crash_line(
        project.project_id_bytes(),
        &[signal_name.as_bytes(), while_a_panic_unwound],
    );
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

/// A hook noting each panic's thread, project and message, composed with the
/// hook before it. It writes nothing: a caught panic records nothing, and one
/// that aborts or escapes the main thread is pinned where the process ends.
fn install_the_panic_hook() {
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_information| {
        let project = the_project_this_thread_works_for();
        let _ = PROJECT_THIS_THREAD_WORKED_FOR_AT_ITS_LAST_PANIC
            .try_with(|at_the_last_panic| at_the_last_panic.set(project));
        let panic_of_this_thread = PanicOfAThread {
            thread: std::thread::current().id(),
            project,
            what_it_said: what_a_panic_said(panic_information.payload()).to_string(),
            location: panic_information
                .location()
                .map(|location| format!(" at {}:{}", location.file(), location.line()))
                .unwrap_or_default(),
        };
        {
            let mut latest_panics = LATEST_PANICS.lock();
            if latest_panics.len() == LATEST_PANICS_KEPT_FOR_AN_ESCAPE_TO_MATCH {
                latest_panics.pop_front();
            }
            latest_panics.push_back(panic_of_this_thread);
        }
        previous_hook(panic_information);
    }));
}

#[cfg(test)]
mod tests;
