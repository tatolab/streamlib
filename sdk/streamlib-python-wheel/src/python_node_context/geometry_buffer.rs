// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A buffer a Python node fills with vertices or indices, which a graphics
//! kernel's draw pulls from.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::sync::Arc;

use pyo3::prelude::*;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;

/// A vertex or index buffer the engine holds, filled once from the bytes a node
/// handed `create_geometry_buffer`.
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
}
