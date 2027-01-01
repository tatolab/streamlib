// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Filling a geometry buffer: the bytes go into a pixel buffer this helper
//! acquired and maps, and the parent copies them from its own mapping of it
//! into the geometry buffer, so no byte travels as hex and the helper never
//! reaches the memory a draw reads.

use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::{
    HelperCheckedOutPixelSurface, HelperProcessGpuExchangeClient, escalate_round_trip_to_parent,
    escalate_round_trip_waiting_on_the_gpu_to_parent, response_field,
};

/// The staging's shape: `gray8`, one byte a pixel, 4096 wide and 256 high, so
/// one refill round trip carries a mebibyte, and one shape is all a helper's
/// refills ever ask the engine's pixel buffer pools for.
const STAGING_WIDTH: u32 = 4096;
const STAGING_HEIGHT: u32 = 256;
const STAGING_FORMAT: &str = "gray8";

impl HelperProcessGpuExchangeClient {
    /// Create a geometry buffer of `byte_size` bytes, every one zero, and take
    /// back the surface id the parent registered it under.
    pub(crate) fn create_geometry_buffer(
        &self,
        python: Python<'_>,
        byte_size: u64,
        usage: &[&'static str],
    ) -> PyResult<String> {
        let op = PyDict::new(python);
        op.set_item("op", "create_geometry_buffer")?;
        op.set_item("byte_size", byte_size.to_string())?;
        op.set_item("usage", usage)?;
        let response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        response_field(&response, "handle_id")?.extract()
    }

    /// Have the parent keep the names of the meshes the geometry buffer `surface_id` holds, one for
    /// each of `first_vertices`.
    pub(crate) fn name_the_meshes_of_a_vertex_buffer(
        &self,
        python: Python<'_>,
        surface_id: &str,
        first_vertices: &[u32],
        names: &[String],
    ) -> PyResult<()> {
        let op = PyDict::new(python);
        op.set_item("op", "name_the_meshes_of_a_vertex_buffer")?;
        op.set_item("surface_id", surface_id)?;
        op.set_item("first_vertices", first_vertices)?;
        op.set_item("names", names)?;
        escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        Ok(())
    }

    /// Write `data` into the geometry buffer `surface_id` from byte `offset`
    /// on, a staging's worth at a time.
    ///
    /// The staging is taken out of its cell for the refill and put back after,
    /// so no lock is held across the round trips, where the GIL is let go and
    /// taken again; a refill on another thread meanwhile acquires a staging of
    /// its own, released once it is done.
    pub(crate) fn refill_geometry_buffer(
        self: &std::sync::Arc<Self>,
        python: Python<'_>,
        surface_id: &str,
        offset: u64,
        data: &[u8],
    ) -> PyResult<()> {
        let taken = self.geometry_buffer_staging.lock().take();
        let staging = match taken {
            Some(staging) => staging,
            None => {
                self.acquire_pixel_buffer(python, STAGING_WIDTH, STAGING_HEIGHT, STAGING_FORMAT)?
            }
        };
        let refilled = self.refill_through(python, &staging, surface_id, offset, data);
        let mut cell = self.geometry_buffer_staging.lock();
        if cell.is_none() {
            *cell = Some(staging);
        } else {
            drop(cell);
            drop(staging);
        }
        refilled
    }

    fn refill_through(
        &self,
        python: Python<'_>,
        staging: &HelperCheckedOutPixelSurface,
        surface_id: &str,
        offset: u64,
        data: &[u8],
    ) -> PyResult<()> {
        let base_address = staging.host_mapped_base_address();
        if base_address.is_null() {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(
                "the staging pixel buffer a geometry buffer is filled through has no host \
                 mapping in this process",
            ));
        }
        let capacity = (staging.bytes_per_row * u64::from(staging.height)) as usize;
        if capacity == 0 {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(
                "the staging pixel buffer a geometry buffer is filled through holds no bytes",
            ));
        }
        let mut landing = offset;
        for chunk in data.chunks(capacity) {
            // SAFETY: the staging's mapping is `bytes_per_row * height` bytes
            // long and `chunk` is at most that; nothing else in this process
            // writes it while it is out of its cell, and the parent reads it
            // only inside the round trip below, after this copy.
            unsafe { std::ptr::copy_nonoverlapping(chunk.as_ptr(), base_address, chunk.len()) };
            let op = PyDict::new(python);
            op.set_item("op", "refill_geometry_buffer")?;
            op.set_item("surface_id", surface_id)?;
            op.set_item("staging_surface_id", &staging.surface_id)?;
            op.set_item("byte_offset", landing.to_string())?;
            op.set_item("byte_count", chunk.len().to_string())?;
            // The engine copies once the draws reading the buffer complete.
            escalate_round_trip_waiting_on_the_gpu_to_parent(
                python,
                &self.escalate_request_to_parent,
                &op,
            )?;
            landing += chunk.len() as u64;
        }
        Ok(())
    }
}
