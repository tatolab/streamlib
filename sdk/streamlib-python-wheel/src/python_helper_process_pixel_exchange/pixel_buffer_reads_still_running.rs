// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pixel buffers this helper's lists still copy out of on the GPU, and the
//! wait a CPU write of one sends first.
//!
//! A list copying out of a pixel buffer is answered at its submit, so the GPU
//! reads the pixel buffer after the reply, and the CPU writes it through this
//! helper's own mapping without waiting on the GPU. The reply names each pixel
//! buffer it reads that way under its batch number, and a later reply names
//! the batch among its completed ones once the GPU has run it. A write of a
//! pixel buffer no such batch still reads asks the engine nothing; one a batch
//! may still read sends `wait_for_the_gpu_reads_of_a_pixel_buffer`, answered
//! once the GPU has read it.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::escalate_round_trip_waiting_on_the_gpu_to_parent;

/// The batch of this helper that last copied out of each pixel buffer, by the
/// pixel buffer's surface id, until a reply names the batch completed.
#[derive(Default)]
pub(crate) struct PixelBufferReadsOfThisHelpersLists {
    batch_reading_each_pixel_buffer: Mutex<HashMap<String, u64>>,
}

impl PixelBufferReadsOfThisHelpersLists {
    /// Note what the reply to a `declare_frame_program` names: each batch in
    /// its `gpu_times_of_completed_batches` no longer reads the pixel buffers
    /// it copied out of, and its own `batch_number` reads each pixel buffer in
    /// its `pixel_buffers_read_after_the_reply`. A field the reply does not
    /// carry, or carries in another shape, notes nothing.
    pub(crate) fn note_what_a_reply_names(&self, reply: &Bound<'_, PyAny>) {
        let field = |name: &str| reply.get_item(name).ok().filter(|value| !value.is_none());
        let completed_batches: Vec<u64> = field("gpu_times_of_completed_batches")
            .and_then(|completed| completed.try_iter().ok())
            .map(|completed| {
                completed
                    .filter_map(|batch| batch.ok()?.get_item("batch_number").ok()?.extract().ok())
                    .collect()
            })
            .unwrap_or_default();
        let read_by_this_batch: Option<(u64, Vec<String>)> = field("batch_number")
            .and_then(|batch_number| batch_number.extract().ok())
            .zip(
                field("pixel_buffers_read_after_the_reply")
                    .and_then(|pixel_buffers| pixel_buffers.extract().ok()),
            );
        let mut batch_reading_each_pixel_buffer = self.batch_reading_each_pixel_buffer.lock();
        if !completed_batches.is_empty() {
            batch_reading_each_pixel_buffer
                .retain(|_, reading| !completed_batches.contains(reading));
        }
        if let Some((batch_number, pixel_buffers)) = read_by_this_batch {
            for surface_id in pixel_buffers {
                batch_reading_each_pixel_buffer.insert(surface_id, batch_number);
            }
        }
    }

    /// The batch that last copied out of the pixel buffer `surface_id` and is
    /// not yet named completed; `None` where none is.
    pub(crate) fn batch_still_reading(&self, surface_id: &str) -> Option<u64> {
        self.batch_reading_each_pixel_buffer
            .lock()
            .get(surface_id)
            .copied()
    }

    /// Note that the engine answered a wait for the reads of the pixel buffer
    /// `surface_id` asked while `batch_number` read it; a batch noted since is
    /// kept.
    fn note_the_reads_waited_for(&self, surface_id: &str, batch_number: u64) {
        let mut batch_reading_each_pixel_buffer = self.batch_reading_each_pixel_buffer.lock();
        if batch_reading_each_pixel_buffer.get(surface_id) == Some(&batch_number) {
            batch_reading_each_pixel_buffer.remove(surface_id);
        }
    }
}

/// What a pixel buffer this helper acquired reaches to wait, before a CPU
/// write, for the GPU's reads of it this helper's lists left running.
pub(crate) struct HelperPixelBufferWritesWaitForTheGpuReads {
    pub(super) reads_of_this_helpers_lists: Arc<PixelBufferReadsOfThisHelpersLists>,
    pub(super) escalate_request_to_parent: Py<PyAny>,
}

impl HelperPixelBufferWritesWaitForTheGpuReads {
    /// Return once no list of this helper still copies out of the pixel
    /// buffer `surface_id` on the GPU: at once, asking nothing, where every
    /// list that did is named completed; otherwise once the engine answers
    /// `wait_for_the_gpu_reads_of_a_pixel_buffer`, whose refusal raises.
    pub(crate) fn wait_for_the_reads_of(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> PyResult<()> {
        let Some(batch_number) = self
            .reads_of_this_helpers_lists
            .batch_still_reading(surface_id)
        else {
            return Ok(());
        };
        let op = PyDict::new(python);
        op.set_item("op", "wait_for_the_gpu_reads_of_a_pixel_buffer")?;
        op.set_item("surface_id", surface_id)?;
        escalate_round_trip_waiting_on_the_gpu_to_parent(
            python,
            &self.escalate_request_to_parent,
            &op,
        )?;
        self.reads_of_this_helpers_lists
            .note_the_reads_waited_for(surface_id, batch_number);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
