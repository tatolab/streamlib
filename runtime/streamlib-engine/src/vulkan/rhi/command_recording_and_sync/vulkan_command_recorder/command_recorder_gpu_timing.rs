// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long the GPU itself spent on a recorder's latest submission, read from
//! two timestamps the recording writes at its start and end.

use std::time::Duration;

use super::*;

/// A two-query timestamp pool and what one of its ticks is worth.
pub(super) struct RecorderGpuTimestamps {
    query_pool: vk::QueryPool,
    nanoseconds_per_tick: f64,
    /// The bits of a timestamp the queue writes; the rest are undefined.
    valid_bits_mask: u64,
    /// The recording in progress reset the pool and wrote its opening
    /// timestamp; timing turned on mid-recording writes nothing until the next.
    opened_in_this_recording: bool,
    /// A submission the queue accepted wrote both timestamps, so the pool's
    /// results are defined once it completes.
    written_by_a_submission: bool,
}

const STARTED: u32 = 0;
const FINISHED: u32 = 1;

impl RhiCommandRecorderInner {
    /// Write a timestamp at the start and the end of every later recording, so
    /// [`Self::gpu_time_of_the_latest_submission`] can say how long the GPU
    /// spent on it apart from any wait around it. Two timestamp writes a
    /// recording is all it costs.
    ///
    /// `false` when this queue writes no timestamps, which Vulkan allows; the
    /// recorder then records as it did before.
    pub(crate) fn time_each_recording_on_the_gpu(&mut self) -> Result<bool> {
        if self.gpu_timestamps.is_some() {
            return Ok(true);
        }
        let instance = self.vulkan_device.instance();
        let physical_device = self.vulkan_device.physical_device();
        let nanoseconds_per_tick = f64::from(
            unsafe { instance.get_physical_device_properties(physical_device) }
                .limits
                .timestamp_period,
        );
        let valid_bits =
            unsafe { instance.get_physical_device_queue_family_properties(physical_device) }
                .get(self.vulkan_device.queue_family_index() as usize)
                .map_or(0, |family| family.timestamp_valid_bits);
        if valid_bits == 0 || nanoseconds_per_tick <= 0.0 {
            return Ok(false);
        }
        let pool_info = vk::QueryPoolCreateInfo::builder()
            .query_type(vk::QueryType::TIMESTAMP)
            .query_count(2)
            .build();
        let query_pool =
            unsafe { self.device.create_query_pool(&pool_info, None) }.map_err(|e| {
                Error::GpuError(format!(
                    "RhiCommandRecorder '{}': vkCreateQueryPool for GPU timing: {e}",
                    self.label
                ))
            })?;
        self.gpu_timestamps = Some(RecorderGpuTimestamps {
            query_pool,
            nanoseconds_per_tick,
            valid_bits_mask: if valid_bits >= 64 {
                u64::MAX
            } else {
                (1u64 << valid_bits) - 1
            },
            opened_in_this_recording: false,
            written_by_a_submission: false,
        });
        Ok(true)
    }

    /// The opening timestamp, written once the command buffer has begun.
    pub(super) fn record_the_opening_gpu_timestamp(&mut self) {
        let Some(timestamps) = &mut self.gpu_timestamps else {
            return;
        };
        timestamps.opened_in_this_recording = true;
        unsafe {
            self.device.cmd_reset_query_pool(
                self.command_buffer,
                timestamps.query_pool,
                STARTED,
                2,
            );
            self.device.cmd_write_timestamp2(
                self.command_buffer,
                vk::PipelineStageFlags2::NONE,
                timestamps.query_pool,
                STARTED,
            );
        }
    }

    /// The closing timestamp, written after every recorded command has
    /// finished and just before the command buffer ends.
    pub(super) fn record_the_closing_gpu_timestamp(&self) {
        let Some(timestamps) = &self.gpu_timestamps else {
            return;
        };
        if !timestamps.opened_in_this_recording {
            return;
        }
        unsafe {
            self.device.cmd_write_timestamp2(
                self.command_buffer,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                timestamps.query_pool,
                FINISHED,
            );
        }
    }

    /// Called once the queue has accepted a submission: a recording that
    /// opened its timestamps has now written both of them.
    pub(super) fn note_the_submission_wrote_its_gpu_timestamps(&mut self) {
        if let Some(timestamps) = &mut self.gpu_timestamps
            && std::mem::take(&mut timestamps.opened_in_this_recording)
        {
            timestamps.written_by_a_submission = true;
        }
    }

    /// How long the GPU spent on the latest submission, from its first command
    /// starting to its last finishing. `None` when timing is off, nothing was
    /// submitted, or the submission has not completed yet: this reads, it
    /// never waits.
    pub(crate) fn gpu_time_of_the_latest_submission(&self) -> Option<Duration> {
        let timestamps = self
            .gpu_timestamps
            .as_ref()
            .filter(|timestamps| timestamps.written_by_a_submission)?;
        // Until the latest submission has run, the pool may still hold the
        // previous one's timestamps, which would read as this one's.
        if !self
            .vulkan_device
            .every_queue_submission_in_snapshot_has_completed(&self.latest_submission)
            .unwrap_or(false)
        {
            return None;
        }
        // Read as u64s, so the results land 8-byte aligned as `_64` requires.
        let mut ticks = [0u64; 2];
        let outcome = unsafe {
            self.device.get_query_pool_results(
                timestamps.query_pool,
                STARTED,
                2,
                std::slice::from_raw_parts_mut(
                    ticks.as_mut_ptr().cast::<u8>(),
                    std::mem::size_of_val(&ticks),
                ),
                std::mem::size_of::<u64>() as vk::DeviceSize,
                vk::QueryResultFlags::_64,
            )
        }
        .ok()?;
        if outcome == vk::SuccessCode::NOT_READY {
            return None;
        }
        let [started, finished] = ticks.map(|tick| tick & timestamps.valid_bits_mask);
        let elapsed_ticks = finished.wrapping_sub(started) & timestamps.valid_bits_mask;
        Some(Duration::from_secs_f64(
            elapsed_ticks as f64 * timestamps.nanoseconds_per_tick / 1e9,
        ))
    }

    /// Free the timestamp pool, once the recorder's work has drained.
    pub(super) fn destroy_the_gpu_timestamps(&mut self) {
        if let Some(timestamps) = self.gpu_timestamps.take() {
            unsafe { self.device.destroy_query_pool(timestamps.query_pool, None) };
        }
    }
}
