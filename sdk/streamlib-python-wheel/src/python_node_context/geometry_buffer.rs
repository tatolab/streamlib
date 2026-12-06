// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A buffer a Python node fills with vertices or indices, which a graphics
//! kernel's draw pulls from.

use std::sync::Arc;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;
use crate::python_node_context::gpu_unreachable_from_a_helper_process_error;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_node_context::kernel_wire_encoding::geometry_buffer_usage_to_wire;

/// A vertex or index buffer the engine holds, which a node fills and fills
/// again with `write`.
///
/// Defined on every platform so the stub's surface is honest everywhere; off
/// Linux and macOS it is unconstructible, because `create_geometry_buffer`
/// refuses before reaching it.
#[pyclass(name = "GeometryBuffer", module = "tatolab.stream", frozen)]
pub(crate) struct PythonGeometryBuffer {
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    pub(crate) surface_id: String,
    pub(crate) byte_size: u64,
    pub(crate) usage: Vec<&'static str>,
    /// The release this buffer owes the engine, paid on drop. `None` only in
    /// tests, which mint a buffer without a parent to hand anything back to.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Drop for PythonGeometryBuffer {
    /// The engine holds the buffer's device memory for as long as this object
    /// lives; a draw in flight keeps its own hold, so letting go of a buffer a
    /// draw reads frees nothing until that draw retires.
    fn drop(&mut self) {
        let Some(exchange_client) = self.helper_process_exchange_client.take() else {
            return;
        };
        Python::attach(|python| {
            exchange_client.release_geometry_buffer(python, &self.surface_id);
        });
    }
}

#[pymethods]
impl PythonGeometryBuffer {
    /// How many bytes the buffer holds.
    #[getter]
    fn byte_size(&self) -> u64 {
        self.byte_size
    }

    /// What a draw may bind the buffer as: some of `vertex` and `index`.
    #[getter]
    fn usage(&self) -> Vec<&'static str> {
        self.usage.clone()
    }

    /// Write `data` into the buffer from byte `offset` on, leaving every other
    /// byte as it was. A draw answered after this returns reads the new bytes;
    /// one answered before it began reads the old. A write past one staging
    /// lands a staging at a time, so a draw from another thread answered while
    /// it runs can read the new bytes of the parts already landed and the old
    /// of the rest. Allowed while a frame runs.
    #[pyo3(signature = (data, offset = 0))]
    fn write(&self, python: Python<'_>, data: &[u8], offset: u64) -> PyResult<()> {
        if offset
            .checked_add(data.len() as u64)
            .is_none_or(|end| end > self.byte_size)
        {
            return Err(PyValueError::new_err(format!(
                "{} byte(s) from byte {offset} do not fit this geometry buffer, which holds {}",
                data.len(),
                self.byte_size
            )));
        }
        if data.is_empty() {
            return Ok(());
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(exchange_client) = &self.helper_process_exchange_client {
            return exchange_client.refill_geometry_buffer(python, &self.surface_id, offset, data);
        }
        let _ = python;
        Err(gpu_unreachable_from_a_helper_process_error())
    }
}

/// Create a geometry buffer of `byte_size` bytes, or of `data`'s length when
/// `byte_size` is `None`, and write `data` at its start: what
/// `create_geometry_buffer` does on either access level.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    allow(unused_variables, reason = "only the Linux and macOS builds read them")
)]
pub(crate) fn create_geometry_buffer_through_the_helper_process_exchange(
    helper_process_exchange_client: Option<&Arc<HelperProcessGpuExchangeClient>>,
    python: Python<'_>,
    data: Option<&[u8]>,
    usage: &[String],
    byte_size: Option<u64>,
) -> PyResult<PythonGeometryBuffer> {
    let data = data.unwrap_or_default();
    let byte_size = byte_size.unwrap_or(data.len() as u64);
    if byte_size == 0 {
        return Err(PyValueError::new_err(
            "a geometry buffer holds at least one byte: give `data`, or a `byte_size` above 0",
        ));
    }
    if data.len() as u64 > byte_size {
        return Err(PyValueError::new_err(format!(
            "`data` holds {} byte(s) and `byte_size` is {byte_size}",
            data.len()
        )));
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(exchange_client) = helper_process_exchange_client {
        let usage = geometry_buffer_usage_to_wire(usage)?;
        let surface_id = exchange_client.create_geometry_buffer(python, byte_size, &usage)?;
        let geometry_buffer = PythonGeometryBuffer {
            surface_id,
            byte_size,
            usage,
            helper_process_exchange_client: Some(Arc::clone(exchange_client)),
        };
        geometry_buffer.write(python, data, 0)?;
        return Ok(geometry_buffer);
    }
    Err(gpu_unreachable_from_a_helper_process_error())
}
