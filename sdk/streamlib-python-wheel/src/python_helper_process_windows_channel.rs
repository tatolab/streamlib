// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Windows helper process's end of its channel to the parent, and the event
//! that wakes its main thread for a lifecycle command.

use std::io::{Read as _, Write as _};
use std::os::windows::io::{AsRawHandle as _, OwnedHandle};
use std::path::PathBuf;

use parking_lot::Mutex;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use streamlib_runtime_client_contract::windows_event::{
    create_an_event_signaled_until_reset, reset_the_event, signal_the_event,
};
use streamlib_runtime_client_contract::windows_named_pipe_stream::NamedPipeStream;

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

/// An event a thread waits on through [`wait_until_readable`](crate::python_helper_scheduling_loop::wait_until_readable), which stays
/// signaled until it is cleared.
#[pyclass(name = "ArrivalEvent", module = "tatolab.runtime._engine", frozen)]
pub(crate) struct PythonArrivalEvent {
    event: OwnedHandle,
}

#[pymethods]
impl PythonArrivalEvent {
    #[new]
    fn create() -> PyResult<Self> {
        Ok(Self {
            event: create_an_event_signaled_until_reset()?,
        })
    }

    fn signal(&self) -> PyResult<()> {
        Ok(signal_the_event(&self.event)?)
    }

    fn clear(&self) -> PyResult<()> {
        Ok(reset_the_event(&self.event)?)
    }

    /// The event's handle, open for as long as this object lives.
    fn handle(&self) -> isize {
        self.event.as_raw_handle() as isize
    }
}
