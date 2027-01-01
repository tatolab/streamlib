// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Pinning a crash of the runtime on the project whose thread crashed it.
//!
//! Failure isolation: a
//! thread working for a project carries the project's id; handlers for the
//! system's fatal faults, a hook on a panic that ends the
//! process, and the ends past a watchdog each append the crashing thread's
//! project to the run-in-progress record — a file opened at the runtime's start
//! and removed at its clean end. A start that finds the record reads it as the
//! last run's crash.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicIsize, AtomicPtr, Ordering};

use crate::core::runtime::projects_loaded_in_this_runtime::loaded_project::what_a_panic_said;
use crate::core::runtime::projects_loaded_in_this_runtime::project_location_and_id::PROJECT_ID_MAXIMUM_LENGTH;
use crate::core::{Error, Result};

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as this_system;
#[cfg(windows)]
use windows as this_system;

pub(crate) use this_system::mark_this_thread_as_working_for;
use this_system::{PathASystemCallTakes, the_project_this_thread_works_for};

/// The longest project id a thread carries for its crash: every id whole, its
/// hash included, so a crash count finds the project by its exact id.
const LONGEST_PROJECT_ID_A_THREAD_CARRIES_FOR_ITS_CRASH: usize = PROJECT_ID_MAXIMUM_LENGTH;

/// The longest line one crash appends to the run-in-progress record.
const LONGEST_RUN_IN_PROGRESS_RECORD_LINE: usize = 512;

/// How many of the latest panics the hook keeps for a panic that escapes the
/// main thread to be matched against.
const LATEST_PANICS_KEPT_FOR_AN_ESCAPE_TO_MATCH: usize = 16;

/// The open file slot's value while no run records.
const NO_RUN_IN_PROGRESS_RECORD: isize = -1;

/// The open file slot's value while a run's record is being begun.
const RUN_IN_PROGRESS_RECORD_BEING_BEGUN: isize = -2;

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

thread_local! {
    // Read by a handler only while this thread unwinds, after the hook has
    // touched it on this thread.
    static PROJECT_THIS_THREAD_WORKED_FOR_AT_ITS_LAST_PANIC: Cell<ProjectThisThreadWorksFor> =
        const { Cell::new(ProjectThisThreadWorksFor::NONE) };
}

/// The run-in-progress record's open file as the system names it, or a negative
/// value while no run records.
static RUN_IN_PROGRESS_RECORD_OPEN_FILE: AtomicIsize = AtomicIsize::new(NO_RUN_IN_PROGRESS_RECORD);

/// The run-in-progress record's path while a run records, for an end that
/// cannot return to remove it; owned by the run that set it.
static RUN_IN_PROGRESS_RECORD_PATH: AtomicPtr<PathASystemCallTakes> =
    AtomicPtr::new(std::ptr::null_mut());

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
        if RUN_IN_PROGRESS_RECORD_OPEN_FILE
            .compare_exchange(
                NO_RUN_IN_PROGRESS_RECORD,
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
                RUN_IN_PROGRESS_RECORD_OPEN_FILE.store(NO_RUN_IN_PROGRESS_RECORD, Ordering::SeqCst);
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
            this_system::the_path_as_a_system_call_takes_it(record_path)
                .map_err(|not_named| refuse(format!("cannot be named: {not_named}")))?;
        let previous_runs_record = match std::fs::read(record_path) {
            Ok(record_bytes) => Some(record_bytes),
            Err(not_read) if not_read.kind() == std::io::ErrorKind::NotFound => None,
            Err(not_read) => return Err(refuse(format!("cannot be read: {not_read}"))),
        };
        if previous_runs_record.is_some() {
            std::fs::remove_file(record_path)
                .map_err(|not_removed| refuse(format!("cannot be replaced: {not_removed}")))?;
        }
        let record_file =
            this_system::create_the_record_file(record_path).map_err(|not_created| {
                if let Some(previous_runs_record) = &previous_runs_record {
                    let _ = std::fs::write(record_path, previous_runs_record);
                }
                refuse(format!("cannot be created: {not_created}"))
            })?;
        this_system::sync_the_directory_of(record_path);
        RUN_IN_PROGRESS_RECORD_PATH.store(
            Box::into_raw(Box::new(record_path_for_an_end_that_cannot_return)),
            Ordering::SeqCst,
        );
        RUN_IN_PROGRESS_RECORD_OPEN_FILE.store(
            this_system::the_open_file_as_the_system_names_it(record_file),
            Ordering::SeqCst,
        );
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
    let record_open_file =
        RUN_IN_PROGRESS_RECORD_OPEN_FILE.swap(NO_RUN_IN_PROGRESS_RECORD, Ordering::SeqCst);
    if record_open_file < 0 {
        return;
    }
    let record_path = RUN_IN_PROGRESS_RECORD_PATH.swap(std::ptr::null_mut(), Ordering::SeqCst);
    this_system::close_the_open_file(record_open_file);
    // SAFETY: a non-null path is the box this run leaked, left to the
    // process's end.
    if let Some(record_path) = unsafe { record_path.as_ref() } {
        this_system::remove_the_file(record_path);
    }
}

/// Close this run's record and let go of its path, so no handler appends to
/// it again.
fn stop_recording_this_run() {
    let record_open_file =
        RUN_IN_PROGRESS_RECORD_OPEN_FILE.swap(NO_RUN_IN_PROGRESS_RECORD, Ordering::SeqCst);
    if record_open_file >= 0 {
        this_system::close_the_open_file(record_open_file);
    }
    let record_path = RUN_IN_PROGRESS_RECORD_PATH.swap(std::ptr::null_mut(), Ordering::SeqCst);
    if !record_path.is_null() {
        // SAFETY: the pointer came from `Box::into_raw` and is reclaimed once.
        drop(unsafe { Box::from_raw(record_path) });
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
    let record_open_file = RUN_IN_PROGRESS_RECORD_OPEN_FILE.load(Ordering::SeqCst);
    if record_open_file < 0 {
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
    // A short or failed write leaves a line the reader skips.
    this_system::write_to_the_open_file(record_open_file, &line[..line_length]);
}

/// Install the fatal-fault handlers and the panic hook, once per process.
fn install_the_crash_handlers_once() {
    static CRASH_HANDLERS_INSTALLED_ONCE_PER_PROCESS: Once = Once::new();
    CRASH_HANDLERS_INSTALLED_ONCE_PER_PROCESS.call_once(|| {
        this_system::make_room_for_the_project_each_thread_works_for();
        install_the_panic_hook();
        this_system::install_the_fatal_fault_handlers();
    });
}

/// Append a line pinning a fatal fault named `cause` on the project the
/// crashing thread works for, or worked for at the panic it is unwinding.
/// Async-signal-safe.
fn pin_a_fatal_fault_on_the_crashing_threads_project(cause: &str) {
    let a_panic_is_unwinding = std::thread::panicking();
    let mut project = the_project_this_thread_works_for();
    if project.is_none() && a_panic_is_unwinding {
        project = PROJECT_THIS_THREAD_WORKED_FOR_AT_ITS_LAST_PANIC
            .try_with(Cell::get)
            .unwrap_or(ProjectThisThreadWorksFor::NONE);
    }
    let while_a_panic_unwound: &[u8] = if a_panic_is_unwinding {
        b" while a panic unwound"
    } else {
        b""
    };
    append_a_crash_line(
        project.project_id_bytes(),
        &[cause.as_bytes(), while_a_panic_unwound],
    );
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

#[cfg(all(test, unix))]
mod tests;
