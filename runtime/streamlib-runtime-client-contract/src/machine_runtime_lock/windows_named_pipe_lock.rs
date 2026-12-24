// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_CONNECTED,
    ERROR_PIPE_NOT_CONNECTED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, SECURITY_IDENTIFICATION};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, DisconnectNamedPipe};
use windows_sys::Win32::System::Threading::{
    CreateEventW, INFINITE, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, SetEvent, WaitForMultipleObjects,
};
use windows_sys::core::BOOL;

use super::{MachineRuntimeLock, MachineRuntimeLockHolder, MachineRuntimeLockRefusal};
use crate::windows_named_pipe::{
    create_the_only_instance_of_a_named_pipe_everyone_may_read,
    every_instance_of_the_named_pipe_is_busy, owner_of_the_named_pipe,
    process_id_serving_the_named_pipe,
};

/// The most a prober keeps the pipe's one instance from the next prober.
const LONGEST_ONE_PROBER_KEEPS_THE_PIPE: Duration = Duration::from_millis(500);

/// How long a probe waits its turn at the pipe before it judges the holder not to answer.
const LONGEST_A_PROBE_WAITS_ITS_TURN: Duration = Duration::from_secs(3);

const WAIT_BEFORE_ASKING_FOR_A_TURN_AGAIN: Duration = Duration::from_millis(5);

/// The lock's named pipe, with a thread that takes each prober's connection and lets it go, so the
/// next prober finds the one instance free.
#[derive(Debug)]
pub(super) struct NamedPipeWithEachProberAnswered {
    stop_answering_event: OwnedHandle,
    answering_thread: Option<std::thread::JoinHandle<()>>,
}

impl NamedPipeWithEachProberAnswered {
    fn start_answering(pipe: OwnedHandle) -> io::Result<Self> {
        let stop_answering_event = create_a_manual_reset_event()?;
        let stop_answering_event_for_the_thread = stop_answering_event.try_clone()?;
        let step_finished_event = create_a_manual_reset_event()?;
        let answering_thread = std::thread::Builder::new()
            .name("tatolab-machine-runtime-lock-probe-answers".to_owned())
            .spawn(move || {
                let steps = PipeStepsEndedByTheStopEvent {
                    pipe,
                    step_finished_event,
                    stop_answering_event: stop_answering_event_for_the_thread,
                };
                steps.answer_each_prober();
            })?;
        Ok(Self {
            stop_answering_event,
            answering_thread: Some(answering_thread),
        })
    }
}

impl Drop for NamedPipeWithEachProberAnswered {
    fn drop(&mut self) {
        // SAFETY: the event is open for as long as `self` is.
        if unsafe { SetEvent(self.stop_answering_event.as_raw_handle()) } == 0 {
            tracing::warn!(
                error = %io::Error::last_os_error(),
                "the thread answering the machine runtime lock's probers could not be told to \
                 stop; the lock stays held until this process exits"
            );
            return;
        }
        // The thread owns the pipe, so the lock is free once it has ended.
        if let Some(answering_thread) = self.answering_thread.take()
            && answering_thread.join().is_err()
        {
            tracing::warn!("the thread answering the machine runtime lock's probers panicked");
        }
    }
}

/// How one overlapped step on the pipe ended.
enum PipeStepEnding {
    Finished,
    Failed(io::Error),
    OutOfTime,
    ToldToStop,
}

struct PipeStepsEndedByTheStopEvent {
    pipe: OwnedHandle,
    step_finished_event: OwnedHandle,
    stop_answering_event: OwnedHandle,
}

impl PipeStepsEndedByTheStopEvent {
    fn answer_each_prober(&self) {
        loop {
            // SAFETY: the pipe is open, and `run` keeps the `OVERLAPPED` until the step has ended.
            let connected = self.run(None, |overlapped| unsafe {
                ConnectNamedPipe(self.pipe.as_raw_handle(), overlapped)
            });
            match connected {
                PipeStepEnding::ToldToStop => return,
                PipeStepEnding::Failed(failure)
                    if failure.raw_os_error() != Some(ERROR_NO_DATA as i32) =>
                {
                    // Returning would close the pipe and free the lock, so the thread stays.
                    tracing::warn!(
                        error = %failure,
                        "the machine runtime lock stopped answering who holds it"
                    );
                    self.wait_until_told_to_stop();
                    return;
                }
                PipeStepEnding::Finished
                | PipeStepEnding::Failed(_)
                | PipeStepEnding::OutOfTime => {}
            }
            if self.wait_for_the_prober_to_leave().is_break() {
                return;
            }
            // SAFETY: the pipe is open; whether a client was still connected does not matter.
            unsafe { DisconnectNamedPipe(self.pipe.as_raw_handle()) };
        }
    }

    /// Wait for the prober to close its end: it reads who serves the pipe only while connected.
    fn wait_for_the_prober_to_leave(&self) -> std::ops::ControlFlow<()> {
        let mut never_filled = [0u8; 1];
        // SAFETY: the pipe is open, and `run` keeps both the `OVERLAPPED` and this call's buffer
        // in use only until the step has ended.
        let left = self.run(
            Some(LONGEST_ONE_PROBER_KEEPS_THE_PIPE),
            |overlapped| unsafe {
                ReadFile(
                    self.pipe.as_raw_handle(),
                    never_filled.as_mut_ptr(),
                    never_filled.len() as u32,
                    std::ptr::null_mut(),
                    overlapped,
                )
            },
        );
        match left {
            PipeStepEnding::ToldToStop => std::ops::ControlFlow::Break(()),
            PipeStepEnding::Finished | PipeStepEnding::Failed(_) | PipeStepEnding::OutOfTime => {
                std::ops::ControlFlow::Continue(())
            }
        }
    }

    /// Start an overlapped step and wait until it ends, `time_allowed` runs out or the thread is
    /// told to stop; the step is over, canceled if need be, when this returns.
    fn run(
        &self,
        time_allowed: Option<Duration>,
        start: impl FnOnce(*mut OVERLAPPED) -> BOOL,
    ) -> PipeStepEnding {
        let mut overlapped = OVERLAPPED {
            hEvent: self.step_finished_event.as_raw_handle(),
            ..Default::default()
        };
        if start(&mut overlapped) != 0 {
            return PipeStepEnding::Finished;
        }
        let failure = io::Error::last_os_error();
        match failure.raw_os_error().map(|code| code as u32) {
            Some(ERROR_IO_PENDING) => {}
            Some(ERROR_PIPE_CONNECTED) => return PipeStepEnding::Finished,
            _ => return PipeStepEnding::Failed(failure),
        }
        let awaited = [
            self.stop_answering_event.as_raw_handle(),
            self.step_finished_event.as_raw_handle(),
        ];
        // SAFETY: both events are open, and the array is as long as said.
        let ended_by = unsafe {
            WaitForMultipleObjects(
                awaited.len() as u32,
                awaited.as_ptr(),
                0,
                time_allowed.map_or(INFINITE, |time_allowed| time_allowed.as_millis() as u32),
            )
        };
        let has_the_step_finished = ended_by == WAIT_OBJECT_0 + 1;
        if !has_the_step_finished {
            // SAFETY: the step was started on this pipe with this `OVERLAPPED`.
            unsafe { CancelIoEx(self.pipe.as_raw_handle(), &overlapped) };
        }
        let mut bytes_moved = 0u32;
        // SAFETY: as above; waiting here is what lets the `OVERLAPPED` go out of scope.
        let succeeded = unsafe {
            GetOverlappedResult(self.pipe.as_raw_handle(), &overlapped, &mut bytes_moved, 1)
        };
        if ended_by == WAIT_OBJECT_0 {
            PipeStepEnding::ToldToStop
        } else if !has_the_step_finished {
            PipeStepEnding::OutOfTime
        } else if succeeded == 0 {
            PipeStepEnding::Failed(io::Error::last_os_error())
        } else {
            PipeStepEnding::Finished
        }
    }

    fn wait_until_told_to_stop(&self) {
        let awaited = [self.stop_answering_event.as_raw_handle()];
        // SAFETY: the event is open, and the array is as long as said.
        unsafe { WaitForMultipleObjects(1, awaited.as_ptr(), 0, INFINITE) };
    }
}

fn create_a_manual_reset_event() -> io::Result<OwnedHandle> {
    // SAFETY: null attributes and a null name ask for a private, unnamed event.
    let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call above just opened this handle and nothing else holds it.
    Ok(unsafe { OwnedHandle::from_raw_handle(event) })
}

/// Where this build's machine runtime lock lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MachineRuntimeLockLocation {
    pub(super) named_pipe_path: PathBuf,
}

impl MachineRuntimeLockLocation {
    #[cfg(not(feature = "machine-directories-under-a-test-root"))]
    pub(super) fn for_this_build() -> Result<Self, MachineRuntimeLockRefusal> {
        Ok(Self {
            named_pipe_path: PathBuf::from(super::MACHINE_RUNTIME_LOCK_NAMED_PIPE_PATH),
        })
    }

    #[cfg(feature = "machine-directories-under-a-test-root")]
    pub(super) fn for_this_build() -> Result<Self, MachineRuntimeLockRefusal> {
        let test_machine_root =
            crate::machine_directories_test_root::TestMachineRoot::from_the_environment()?;
        Ok(Self {
            named_pipe_path: PathBuf::from(format!(
                "{}-{}",
                super::MACHINE_RUNTIME_LOCK_NAMED_PIPE_PATH,
                crate::windows_named_pipe::name_fingerprint_of(test_machine_root.path())
            )),
        })
    }

    fn displayed(&self) -> String {
        format!("the named pipe {}", self.named_pipe_path.display())
    }

    fn could_not_be_taken(&self, source: io::Error) -> MachineRuntimeLockRefusal {
        MachineRuntimeLockRefusal::CouldNotBeTaken {
            lock: self.displayed(),
            source,
        }
    }

    fn held_by_a_process_that_does_not_answer(&self) -> MachineRuntimeLockRefusal {
        MachineRuntimeLockRefusal::HeldByAProcessThatDoesNotAnswer {
            lock: self.displayed(),
        }
    }
}

pub(super) fn take_the_machine_runtime_lock_at(
    location: &MachineRuntimeLockLocation,
) -> Result<MachineRuntimeLock, MachineRuntimeLockRefusal> {
    // A pipe keeps its name after its holder exits, until the last prober still connected leaves.
    let gives_up_at = Instant::now() + LONGEST_A_PROBE_WAITS_ITS_TURN;
    loop {
        match create_the_only_instance_of_a_named_pipe_everyone_may_read(&location.named_pipe_path)
        {
            Ok(pipe) => {
                return NamedPipeWithEachProberAnswered::start_answering(pipe)
                    .map(|named_pipe| MachineRuntimeLock {
                        _named_pipe: named_pipe,
                    })
                    .map_err(|source| location.could_not_be_taken(source));
            }
            Err(failure) if says_the_pipe_is_another_processes(&failure) => {}
            Err(failure) => return Err(location.could_not_be_taken(failure)),
        }
        if let Some(holder) = holder_of_the_machine_runtime_lock_at(location)? {
            return Err(MachineRuntimeLockRefusal::HeldByAnotherRuntime { holder });
        }
        if Instant::now() >= gives_up_at {
            return Err(location.held_by_a_process_that_does_not_answer());
        }
        std::thread::sleep(WAIT_BEFORE_ASKING_FOR_A_TURN_AGAIN);
    }
}

/// Windows refuses a pipe's first instance as access denied while another process has the name.
fn says_the_pipe_is_another_processes(failure: &io::Error) -> bool {
    failure.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)
        || every_instance_of_the_named_pipe_is_busy(failure)
}

/// Whether asking a connected pipe who serves it failed because its server has let it go.
fn says_the_holder_let_the_prober_go(failure: &io::Error) -> bool {
    failure.kind() == io::ErrorKind::BrokenPipe
        || failure.raw_os_error() == Some(ERROR_PIPE_NOT_CONNECTED as i32)
}

pub(super) fn holder_of_the_machine_runtime_lock_at(
    location: &MachineRuntimeLockLocation,
) -> Result<Option<MachineRuntimeLockHolder>, MachineRuntimeLockRefusal> {
    let gives_up_at = Instant::now() + LONGEST_A_PROBE_WAITS_ITS_TURN;
    loop {
        let opened = OpenOptions::new()
            .read(true)
            // Whoever serves the pipe may read who asks, and may not act as them.
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(&location.named_pipe_path);
        match opened {
            Ok(connected_prober) => match holder_serving(&connected_prober) {
                Ok(holder) => return Ok(Some(holder)),
                Err(failure) if says_the_holder_let_the_prober_go(&failure) => {}
                Err(failure) => return Err(location.could_not_be_taken(failure)),
            },
            Err(failure) if failure.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(failure) if every_instance_of_the_named_pipe_is_busy(&failure) => {}
            Err(failure) => return Err(location.could_not_be_taken(failure)),
        }
        if Instant::now() >= gives_up_at {
            return Err(location.held_by_a_process_that_does_not_answer());
        }
        std::thread::sleep(WAIT_BEFORE_ASKING_FOR_A_TURN_AGAIN);
    }
}

fn holder_serving(connected_prober: &File) -> io::Result<MachineRuntimeLockHolder> {
    let process_id = process_id_serving_the_named_pipe(connected_prober)?;
    let owner = owner_of_the_named_pipe(connected_prober)?;
    Ok(MachineRuntimeLockHolder {
        user_name: owner.account_name,
        user_security_identifier: owner.security_identifier,
        pid: process_id as i32,
        executable: executable_of_the_process(process_id),
    })
}

/// The executable `process_id` runs; `None` for one Windows does not let this user ask about, as
/// another user's process is.
fn executable_of_the_process(process_id: u32) -> Option<PathBuf> {
    /// The longest path Windows holds.
    const LONGEST_PATH_UNITS: usize = 32_768;
    // SAFETY: plain process lookup; the handle is owned below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
    if process.is_null() {
        return None;
    }
    // SAFETY: the call above just opened this handle and nothing else holds it.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let mut path = vec![0u16; LONGEST_PATH_UNITS];
    let mut path_units = path.len() as u32;
    // SAFETY: the process handle is open, and the buffer is live and as long as said.
    let named = unsafe {
        QueryFullProcessImageNameW(
            process.as_raw_handle(),
            PROCESS_NAME_WIN32,
            path.as_mut_ptr(),
            &mut path_units,
        )
    };
    if named == 0 {
        return None;
    }
    Some(PathBuf::from(
        <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(
            path.get(..path_units as usize)?,
        ),
    ))
}
