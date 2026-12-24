// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Windows helper process's end of its channel to the parent, and the event
//! that wakes its main thread for a lifecycle command.

use std::io::{Read as _, Write as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle, RawHandle};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use streamlib_runtime_client_contract::windows_named_pipe_stream::NamedPipeStream;
use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForSingleObject,
};

/// How often a wait looks for a Python signal, which wakes no wait on Windows.
const PYTHON_SIGNALS_ARE_LOOKED_FOR_EVERY: Duration = Duration::from_millis(50);

/// The pipe a helper process talks to its parent over. One thread may read
/// while another writes.
#[pyclass(name = "ParentProcessPipe", module = "tatolab.runtime._engine", frozen)]
pub(crate) struct PythonParentProcessPipe {
    pipe: NamedPipeStream,
    reading: Mutex<NamedPipeStream>,
    writing: Mutex<NamedPipeStream>,
}

#[pymethods]
impl PythonParentProcessPipe {
    /// Connect to the pipe the parent serves at `path`.
    #[new]
    fn connect(python: Python<'_>, path: PathBuf) -> PyResult<Self> {
        python.detach(|| {
            let pipe = NamedPipeStream::connect(&path)?;
            let reading = Mutex::new(pipe.try_clone()?);
            let writing = Mutex::new(pipe.try_clone()?);
            Ok(Self {
                pipe,
                reading,
                writing,
            })
        })
    }

    /// Up to `most_bytes` bytes, waiting for the first; none once the parent
    /// has closed its end.
    fn read<'python>(
        &self,
        python: Python<'python>,
        most_bytes: usize,
    ) -> PyResult<Bound<'python, PyBytes>> {
        let mut bytes = vec![0; most_bytes];
        let read = python.detach(|| self.reading.lock().read(&mut bytes))?;
        bytes.truncate(read);
        Ok(PyBytes::new(python, &bytes))
    }

    /// Write every byte of `bytes`.
    fn write(&self, python: Python<'_>, bytes: &[u8]) -> PyResult<()> {
        Ok(python.detach(|| self.writing.lock().write_all(bytes))?)
    }

    /// Close this end, waking a thread reading it.
    fn close(&self) {
        self.pipe.shut_down_both_ways();
    }
}

/// An event a thread waits on through [`wait_until_readable`], which stays
/// signaled until it is cleared.
#[pyclass(name = "ArrivalEvent", module = "tatolab.runtime._engine", frozen)]
pub(crate) struct PythonArrivalEvent {
    event: OwnedHandle,
}

#[pymethods]
impl PythonArrivalEvent {
    #[new]
    fn create() -> PyResult<Self> {
        // SAFETY: both pointers may be null, for the default security and no name.
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: the handle was just opened, and nothing else owns it.
        Ok(Self {
            event: unsafe { OwnedHandle::from_raw_handle(event) },
        })
    }

    fn signal(&self) -> PyResult<()> {
        // SAFETY: the event is open for as long as `self`.
        if unsafe { SetEvent(self.event.as_raw_handle()) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }

    fn clear(&self) -> PyResult<()> {
        // SAFETY: the event is open for as long as `self`.
        if unsafe { ResetEvent(self.event.as_raw_handle()) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }

    /// The event's handle, open for as long as this object lives.
    fn handle(&self) -> isize {
        self.event.as_raw_handle() as isize
    }
}

/// Wait up to `longest_wait_seconds` (forever when `None`) for the event whose
/// handle is `waited_on` to be signaled, with the GIL released; whether it was.
#[pyfunction]
#[pyo3(signature = (waited_on, longest_wait_seconds=None))]
pub(crate) fn wait_until_readable(
    python: Python<'_>,
    waited_on: isize,
    longest_wait_seconds: Option<f64>,
) -> PyResult<bool> {
    let deadline = longest_wait_seconds
        .and_then(|seconds| Duration::try_from_secs_f64(seconds.max(0.0)).ok())
        .and_then(|longest_wait| Instant::now().checked_add(longest_wait));
    loop {
        let left = deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
        let this_wait = left.map_or(PYTHON_SIGNALS_ARE_LOOKED_FOR_EVERY, |left| {
            left.min(PYTHON_SIGNALS_ARE_LOOKED_FOR_EVERY)
        });
        if python.detach(|| was_signaled_within(waited_on, this_wait))? {
            return Ok(true);
        }
        python.check_signals()?;
        if left.is_some_and(|left| left <= this_wait) {
            return Ok(false);
        }
    }
}

fn was_signaled_within(waited_on: isize, longest_wait: Duration) -> std::io::Result<bool> {
    let milliseconds = longest_wait.as_micros().div_ceil(1000) as u32;
    // SAFETY: a wait on a handle this process does not hold fails and touches nothing.
    match unsafe { WaitForSingleObject(waited_on as RawHandle, milliseconds) } {
        WAIT_OBJECT_0 => Ok(true),
        WAIT_TIMEOUT => Ok(false),
        _ => Err(std::io::Error::last_os_error()),
    }
}
