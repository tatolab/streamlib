// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long the GPU itself spent on a recorder's latest submission, and on
//! each part of it, read from timestamps the recording writes at its start,
//! at each mark between its commands, and at its end.

use std::time::Duration;

use super::*;
use crate::vulkan::rhi::device::vulkan_device::{
    GpuMomentsOnTheMachinesClock, TicksOfAQueuesTimestamps,
};

/// A timestamp pool and what one of its ticks is worth.
pub(super) struct RecorderGpuTimestamps {
    query_pool: vk::QueryPool,
    /// The most marks one recording writes; a mark past them writes nothing.
    /// The pool holds an opening and a closing timestamp beside them.
    most_marks: u32,
    ticks: TicksOfAQueuesTimestamps,
    /// How many timestamps the recording in progress has written: its opening
    /// one, then one per mark. 0 when it wrote no opening timestamp, as when
    /// timing turned on mid-recording, so it writes nothing until the next.
    written_in_this_recording: u32,
    /// How many timestamps the latest submission the queue accepted wrote,
    /// its closing one included, so the pool's results are defined once it
    /// completes. 0 until a timed recording is submitted.
    written_by_the_latest_submission: u32,
}

/// How many timestamps a pool holds for recordings of up to `most_marks` marks:
/// the opening one, the marks and the closing one.
const fn timestamps_of_a_recording_of(most_marks: u32) -> u32 {
    most_marks + 2
}

/// The fewest marks a pool is made for, so a recorder handed lists of a few
/// passes more each time makes a new pool seldom.
const FEWEST_MARKS_A_POOL_IS_MADE_FOR: u32 = 64;

impl RhiCommandRecorderInner {
    /// Write a timestamp at the start and the end of every later recording, so
    /// [`Self::gpu_time_of_the_latest_submission`] can say how long the GPU
    /// spent on it apart from any wait around it, and at each
    /// [`Self::record_a_gpu_timestamp_mark`], so
    /// [`Self::gpu_times_between_the_latest_submissions_marks`] can say how
    /// long each part took. One timestamp write each is all it costs.
    ///
    /// Each recording has room for `marks` marks at least: a recorder timing
    /// with room for fewer makes a larger pool, letting go of the times of its
    /// latest submission, which must have completed.
    ///
    /// `false` when this queue writes no timestamps, which Vulkan allows; the
    /// recorder then records as it did before.
    pub(crate) fn time_each_recording_on_the_gpu(&mut self, marks: u32) -> Result<bool> {
        if let Some(timestamps) = &self.gpu_timestamps {
            if marks <= timestamps.most_marks {
                return Ok(true);
            }
            if timestamps.written_in_this_recording > 0
                || !self.the_latest_submission_has_completed()
            {
                return Err(Error::GpuError(format!(
                    "RhiCommandRecorder '{}': room for {marks} GPU timestamp marks is made only \
                     between recordings, once the latest submission has completed",
                    self.label
                )));
            }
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
                .get(self.queue_family_index as usize)
                .map_or(0, |family| family.timestamp_valid_bits);
        if valid_bits == 0 || nanoseconds_per_tick <= 0.0 {
            return Ok(false);
        }
        let most_marks = marks
            .max(FEWEST_MARKS_A_POOL_IS_MADE_FOR)
            .next_power_of_two();
        let pool_info = vk::QueryPoolCreateInfo::builder()
            .query_type(vk::QueryType::TIMESTAMP)
            .query_count(timestamps_of_a_recording_of(most_marks))
            .build();
        let query_pool =
            unsafe { self.device.create_query_pool(&pool_info, None) }.map_err(|e| {
                Error::GpuError(format!(
                    "RhiCommandRecorder '{}': vkCreateQueryPool for GPU timing: {e}",
                    self.label
                ))
            })?;
        self.destroy_the_gpu_timestamps();
        self.gpu_timestamps = Some(RecorderGpuTimestamps {
            query_pool,
            most_marks,
            ticks: TicksOfAQueuesTimestamps {
                nanoseconds_per_tick,
                valid_bits_mask: if valid_bits >= 64 {
                    u64::MAX
                } else {
                    (1u64 << valid_bits) - 1
                },
            },
            written_in_this_recording: 0,
            written_by_the_latest_submission: 0,
        });
        Ok(true)
    }

    /// The opening timestamp, written once the command buffer has begun.
    pub(super) fn record_the_opening_gpu_timestamp(&mut self) {
        let Some(timestamps) = &mut self.gpu_timestamps else {
            return;
        };
        timestamps.written_in_this_recording = 1;
        unsafe {
            self.device.cmd_reset_query_pool(
                self.command_buffer,
                timestamps.query_pool,
                0,
                timestamps_of_a_recording_of(timestamps.most_marks),
            );
            self.device.cmd_write_timestamp2(
                self.command_buffer,
                vk::PipelineStageFlags2::NONE,
                timestamps.query_pool,
                0,
            );
        }
    }

    /// Write a timestamp once every command recorded so far has finished, so
    /// [`Self::gpu_times_between_the_latest_submissions_marks`] reads the time
    /// from the previous mark, or the recording's start, to here. Does nothing
    /// when timing is off, the recording wrote no opening timestamp, or it has
    /// written as many marks as it has room for.
    pub(crate) fn record_a_gpu_timestamp_mark(&mut self) {
        let Some(timestamps) = &mut self.gpu_timestamps else {
            return;
        };
        let written = timestamps.written_in_this_recording;
        if written == 0 || written > timestamps.most_marks {
            return;
        }
        timestamps.written_in_this_recording = written + 1;
        unsafe {
            self.device.cmd_write_timestamp2(
                self.command_buffer,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                timestamps.query_pool,
                written,
            );
        }
    }

    /// The closing timestamp, written after every recorded command has
    /// finished and just before the command buffer ends.
    pub(super) fn record_the_closing_gpu_timestamp(&mut self) {
        let Some(timestamps) = &mut self.gpu_timestamps else {
            return;
        };
        let written = timestamps.written_in_this_recording;
        if written == 0 {
            return;
        }
        timestamps.written_in_this_recording = written + 1;
        unsafe {
            self.device.cmd_write_timestamp2(
                self.command_buffer,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                timestamps.query_pool,
                written,
            );
        }
    }

    /// Forget the timestamps of a recording abandoned before its submit: it is
    /// in progress no more, and none of them is ever written.
    pub(super) fn forget_the_gpu_timestamps_of_the_recording(&mut self) {
        if let Some(timestamps) = &mut self.gpu_timestamps {
            timestamps.written_in_this_recording = 0;
        }
    }

    /// Called once the queue has accepted a submission: a recording that
    /// opened its timestamps has now written every one of them.
    pub(super) fn note_the_submission_wrote_its_gpu_timestamps(&mut self) {
        if let Some(timestamps) = &mut self.gpu_timestamps {
            let written = std::mem::take(&mut timestamps.written_in_this_recording);
            if written > 0 {
                timestamps.written_by_the_latest_submission = written;
            }
        }
    }

    /// How long the GPU spent on the latest submission, from its first command
    /// starting to its last finishing. `None` when timing is off, nothing was
    /// submitted, or the submission has not completed yet: this reads, it
    /// never waits.
    pub(crate) fn gpu_time_of_the_latest_submission(&self) -> Option<Duration> {
        let ticks = self.timestamps_of_the_latest_submission()?;
        Some(self.duration_between(*ticks.first()?, *ticks.last()?))
    }

    /// How long the GPU spent on each part of the latest submission between
    /// its marks: from its start to its first mark, then from each mark to
    /// the next, one entry per mark. `None` when
    /// [`Self::gpu_time_of_the_latest_submission`] is.
    pub(crate) fn gpu_times_between_the_latest_submissions_marks(&self) -> Option<Vec<Duration>> {
        let ticks = self.timestamps_of_the_latest_submission()?;
        // The last timestamp is the closing one, which no mark wrote.
        let up_to_the_last_mark = &ticks[..ticks.len() - 1];
        Some(
            up_to_the_last_mark
                .windows(2)
                .map(|pair| self.duration_between(pair[0], pair[1]))
                .collect(),
        )
    }

    /// When, on the machine's monotonic clock, the latest submission started and then wrote each
    /// of its marks, submitted `submitted_ago`. `None` when
    /// [`Self::gpu_time_of_the_latest_submission`] is, on a device that does not read its GPU's
    /// clock, and for one so long ago that its queue's timestamps may have wrapped since.
    pub(crate) fn start_and_marks_of_the_latest_submission_on_the_machines_clock(
        &self,
        submitted_ago: Duration,
    ) -> Option<GpuMomentsOnTheMachinesClock> {
        let written = self.timestamps_of_the_latest_submission()?;
        // The last timestamp is the closing one, which no mark wrote.
        self.vulkan_device.gpu_timestamps_on_the_machines_clock(
            &written[..written.len() - 1],
            self.gpu_timestamps.as_ref()?.ticks,
            submitted_ago,
        )
    }

    /// Whether [`Self::start_and_marks_of_the_latest_submission_on_the_machines_clock`] can ever
    /// answer: its recordings are timed, on a device that reads its GPU's clock.
    pub(crate) fn tells_when_its_submissions_ran_on_the_machines_clock(&self) -> bool {
        self.gpu_timestamps.is_some() && self.vulkan_device.reads_its_gpus_clock()
    }

    /// Every timestamp the latest submission wrote, in order and masked to
    /// the bits the queue writes, once it has completed.
    fn timestamps_of_the_latest_submission(&self) -> Option<Vec<u64>> {
        let timestamps = self
            .gpu_timestamps
            .as_ref()
            .filter(|timestamps| timestamps.written_by_the_latest_submission >= 2)?;
        // Until the latest submission has run, the pool may still hold the
        // previous one's timestamps, which would read as this one's.
        if !self.the_latest_submission_has_completed() {
            return None;
        }
        // Read as u64s, so the results land 8-byte aligned as `_64` requires.
        let mut ticks = vec![0u64; timestamps.written_by_the_latest_submission as usize];
        let outcome = unsafe {
            self.device.get_query_pool_results(
                timestamps.query_pool,
                0,
                timestamps.written_by_the_latest_submission,
                std::slice::from_raw_parts_mut(
                    ticks.as_mut_ptr().cast::<u8>(),
                    std::mem::size_of_val(ticks.as_slice()),
                ),
                std::mem::size_of::<u64>() as vk::DeviceSize,
                vk::QueryResultFlags::_64,
            )
        }
        .ok()?;
        if outcome == vk::SuccessCode::NOT_READY {
            return None;
        }
        for tick in &mut ticks {
            *tick &= timestamps.ticks.valid_bits_mask;
        }
        Some(ticks)
    }

    /// The time from timestamp `from` to timestamp `to`, across a wrap of the
    /// queue's valid bits. Only called with timing on.
    fn duration_between(&self, from: u64, to: u64) -> Duration {
        let Some(timestamps) = &self.gpu_timestamps else {
            return Duration::ZERO;
        };
        let elapsed_ticks = to.wrapping_sub(from) & timestamps.ticks.valid_bits_mask;
        Duration::from_secs_f64(elapsed_ticks as f64 * timestamps.ticks.nanoseconds_per_tick / 1e9)
    }

    /// Free the timestamp pool, if there is one, once the recorder's work has
    /// drained.
    pub(super) fn destroy_the_gpu_timestamps(&mut self) {
        if let Some(timestamps) = self.gpu_timestamps.take() {
            unsafe { self.device.destroy_query_pool(timestamps.query_pool, None) };
        }
    }
}
