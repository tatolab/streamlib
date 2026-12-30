// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long the GPU took over each submission made for a node of a recorded project, told by two
//! command buffers beside the submission's own: one before its first, which writes a timestamp once
//! everything handed to the queue earlier has finished, and one after its last.
//!
//! The recorder of a pass list writes timestamps of its own between the passes, and its submissions
//! are left as they are.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use super::{HostVulkanDevice, TicksOfAQueuesTimestamps};
use crate::core::performance_recording::{
    QueueARecordedPassRanOn, ReadsTheGraphicsWorkItTimedForARecording, SubmissionForARecordedRun,
    WhenGraphicsPassesRan,
};
use crate::core::{Error, Result};
use crate::vulkan::rhi::command_recording_and_sync::vulkan_queue_submission_completion::{
    HostVulkanQueueSubmissionsSnapshot, HostVulkanSubmissionQueue,
};
use crate::vulkan::rhi::device::whose_work_a_queue_submission_carries::the_one_recorded_run_this_thread_submits_for;

/// The most submissions to one queue timed at once, past which one is counted lost: more than the
/// engine ever has with the GPU, unless that is stuck.
const MOST_TIMED_AT_ONCE_ON_A_QUEUE: usize = 256;

/// How many timestamps are written around a submission: one before it and one after.
const TIMESTAMPS_AROUND_A_SUBMISSION: u32 = 2;

/// How a recording learns how long the GPU took over a submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HowARecordingTimesASubmission<'name> {
    /// Its own command buffers write timestamps, which whoever submits it records.
    ByTimestampsOfItsOwn,
    /// From its first command buffer to its last, as one slice of this name.
    AsOneSliceNamed(&'name str),
}

/// The two command buffers that write the timestamps around a submission, recorded once.
#[derive(Debug)]
struct TimestampsAroundASubmission {
    query_pool: vk::QueryPool,
    before: vk::CommandBuffer,
    after: vk::CommandBuffer,
}

/// A submission about to be made with timestamps around it.
pub(super) struct SubmissionAboutToBeTimed {
    timestamps: TimestampsAroundASubmission,
    made_for: SubmissionForARecordedRun,
    name: String,
    queue: HostVulkanSubmissionQueue,
}

/// A submission the GPU has, with timestamps around it.
struct SubmissionBeingTimed {
    timestamps: TimestampsAroundASubmission,
    made_for: SubmissionForARecordedRun,
    name: String,
    submission: HostVulkanQueueSubmissionsSnapshot,
    submitted_at: Instant,
}

/// The timestamps written around submissions to one queue.
struct TimestampsOnAQueue {
    command_pool: vk::CommandPool,
    ticks: TicksOfAQueuesTimestamps,
    made: usize,
    idle: Vec<TimestampsAroundASubmission>,
    with_the_gpu: VecDeque<SubmissionBeingTimed>,
}

/// The submissions to each queue timed for a recording, made as each queue's first is.
#[derive(Default)]
pub(super) struct QueueSubmissionsTimedForARecording {
    on_each_queue: Mutex<[Option<TimestampsOnAQueue>; HostVulkanSubmissionQueue::COUNT]>,
}

impl QueueSubmissionsTimedForARecording {
    fn lock(
        &self,
    ) -> MutexGuard<'_, [Option<TimestampsOnAQueue>; HostVulkanSubmissionQueue::COUNT]> {
        self.on_each_queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Destroy every timestamp of `device`, which has finished all its work and is about to be
    /// destroyed.
    pub(super) fn destroy(&mut self, device: &vulkanalia::Device) {
        for on_the_queue in self.lock().iter_mut().filter_map(Option::take) {
            let with_the_gpu = on_the_queue
                .with_the_gpu
                .into_iter()
                .map(|submission| submission.timestamps);
            for timestamps in on_the_queue.idle.into_iter().chain(with_the_gpu) {
                unsafe { device.destroy_query_pool(timestamps.query_pool, None) };
            }
            unsafe { device.destroy_command_pool(on_the_queue.command_pool, None) };
        }
    }
}

impl SubmissionAboutToBeTimed {
    /// The command buffers of each of `submits`, with the timestamps written before the first and
    /// after the last. `None` where they have none.
    ///
    /// # Safety
    /// `submits` are valid for `vkQueueSubmit2`.
    pub(super) unsafe fn command_buffers_with_the_timestamps_around(
        &self,
        submits: &[vk::SubmitInfo2],
    ) -> Option<Vec<Vec<vk::CommandBufferSubmitInfo>>> {
        let has_work = |submit: &vk::SubmitInfo2| submit.command_buffer_info_count > 0;
        let first = submits.iter().position(has_work)?;
        let last = submits.iter().rposition(has_work)?;
        let writing = |command_buffer| {
            vk::CommandBufferSubmitInfo::builder()
                .command_buffer(command_buffer)
                .build()
        };
        Some(
            submits
                .iter()
                .enumerate()
                .map(|(place, submit)| {
                    let its_own: &[vk::CommandBufferSubmitInfo] = if has_work(submit) {
                        // SAFETY: a valid submit info points at that many live infos.
                        unsafe {
                            std::slice::from_raw_parts(
                                submit.command_buffer_infos,
                                submit.command_buffer_info_count as usize,
                            )
                        }
                    } else {
                        &[]
                    };
                    (place == first)
                        .then(|| writing(self.timestamps.before))
                        .into_iter()
                        .chain(its_own.iter().copied())
                        .chain((place == last).then(|| writing(self.timestamps.after)))
                        .collect()
                })
                .collect(),
        )
    }
}

impl HostVulkanDevice {
    /// Get ready to time a submission this thread is about to make to `queue`, where `how` has it
    /// timed around and it is for a node of a recorded project. Records first what has completed of
    /// those timed before. One that can't be timed is counted lost by the recording.
    pub(super) fn time_a_submission_for_a_recording(
        &self,
        queue: HostVulkanSubmissionQueue,
        how: HowARecordingTimesASubmission<'_>,
    ) -> Option<SubmissionAboutToBeTimed> {
        let HowARecordingTimesASubmission::AsOneSliceNamed(name) = how else {
            return None;
        };
        let run = the_one_recorded_run_this_thread_submits_for()?;
        if !self.resets_queries_from_the_host || !self.reads_its_gpus_clock() {
            return None;
        }
        let made_for = run.about_to_submit_timed_by(self.itself.get()?)?;
        self.record_the_submissions_timed_that_completed();
        match self.timestamps_to_write_around_a_submission_to(queue) {
            Ok(timestamps) => Some(SubmissionAboutToBeTimed {
                timestamps: timestamps?,
                made_for,
                name: name.to_owned(),
                queue,
            }),
            Err(refusal) => {
                tracing::warn!(%refusal, "a recording lacks when a submission ran");
                drop(made_for.submitted(true));
                None
            }
        }
    }

    /// `None` where `queue` writes no timestamps.
    fn timestamps_to_write_around_a_submission_to(
        &self,
        queue: HostVulkanSubmissionQueue,
    ) -> Result<Option<TimestampsAroundASubmission>> {
        let mut on_each_queue = self.queue_submissions_timed_for_a_recording.lock();
        let on_the_queue = match &mut on_each_queue[queue.index()] {
            Some(on_the_queue) => on_the_queue,
            not_made_yet => {
                let queue_family_index = match queue {
                    HostVulkanSubmissionQueue::Graphics => Some(self.queue_family_index),
                    HostVulkanSubmissionQueue::Transfer => Some(self.transfer_queue_family_index),
                    HostVulkanSubmissionQueue::Compute => self.compute_queue_family_index,
                };
                let Some((queue_family_index, ticks)) = queue_family_index
                    .and_then(|family| Some((family, self.ticks_of_a_queue_family(family)?)))
                else {
                    return Ok(None);
                };
                not_made_yet.insert(self.timestamps_on_a_queue_of(queue_family_index, ticks)?)
            }
        };
        let timestamps = match on_the_queue.idle.pop() {
            Some(idle) => idle,
            None => self.timestamps_made_on(on_the_queue)?,
        };
        // SAFETY: the device resets queries from the host, and the submission that wrote these last
        // has completed.
        unsafe {
            self.device
                .reset_query_pool(timestamps.query_pool, 0, TIMESTAMPS_AROUND_A_SUBMISSION);
        }
        Ok(Some(timestamps))
    }

    fn timestamps_on_a_queue_of(
        &self,
        queue_family_index: u32,
        ticks: TicksOfAQueuesTimestamps,
    ) -> Result<TimestampsOnAQueue> {
        let pool_info = vk::CommandPoolCreateInfo::builder()
            .queue_family_index(queue_family_index)
            .build();
        let command_pool =
            unsafe { self.device.create_command_pool(&pool_info, None) }.map_err(|e| {
                Error::GpuError(format!("command pool for a recording's timestamps: {e}"))
            })?;
        Ok(TimestampsOnAQueue {
            command_pool,
            ticks,
            made: 0,
            idle: Vec::new(),
            with_the_gpu: VecDeque::new(),
        })
    }

    fn timestamps_made_on(
        &self,
        on_the_queue: &mut TimestampsOnAQueue,
    ) -> Result<TimestampsAroundASubmission> {
        let refused =
            |e: vk::ErrorCode| Error::GpuError(format!("timestamps around a submission: {e}"));
        if on_the_queue.made == MOST_TIMED_AT_ONCE_ON_A_QUEUE {
            return Err(Error::GpuError(format!(
                "{MOST_TIMED_AT_ONCE_ON_A_QUEUE} submissions to one queue are timed already"
            )));
        }
        let query_pool_info = vk::QueryPoolCreateInfo::builder()
            .query_type(vk::QueryType::TIMESTAMP)
            .query_count(TIMESTAMPS_AROUND_A_SUBMISSION)
            .build();
        let query_pool =
            unsafe { self.device.create_query_pool(&query_pool_info, None) }.map_err(refused)?;
        let recorded = [0, 1].map(|query| {
            self.command_buffer_writing_a_timestamp(on_the_queue.command_pool, query_pool, query)
        });
        match recorded {
            [Ok(before), Ok(after)] => {
                on_the_queue.made += 1;
                Ok(TimestampsAroundASubmission {
                    query_pool,
                    before,
                    after,
                })
            }
            [Err(e), _] | [_, Err(e)] => {
                // SAFETY: neither command buffer that names the pool is ever submitted.
                unsafe { self.device.destroy_query_pool(query_pool, None) };
                Err(refused(e))
            }
        }
    }

    /// A command buffer of `command_pool` that writes `query` of `query_pool` once everything
    /// before it on its queue has finished.
    fn command_buffer_writing_a_timestamp(
        &self,
        command_pool: vk::CommandPool,
        query_pool: vk::QueryPool,
        query: u32,
    ) -> std::result::Result<vk::CommandBuffer, vk::ErrorCode> {
        let allocated = vk::CommandBufferAllocateInfo::builder()
            .command_pool(command_pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        unsafe {
            let command_buffer = self.device.allocate_command_buffers(&allocated)?[0];
            self.device
                .begin_command_buffer(command_buffer, &vk::CommandBufferBeginInfo::default())?;
            self.device.cmd_write_timestamp2(
                command_buffer,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                query_pool,
                query,
            );
            self.device.end_command_buffer(command_buffer)?;
            Ok(command_buffer)
        }
    }

    /// Record `timed` once it completes, which the queue took as `submission`.
    pub(super) fn read_once_it_completes(
        &self,
        timed: SubmissionAboutToBeTimed,
        submission: HostVulkanQueueSubmissionsSnapshot,
        submitted_at: Instant,
    ) {
        let mut on_each_queue = self.queue_submissions_timed_for_a_recording.lock();
        if let Some(on_the_queue) = &mut on_each_queue[timed.queue.index()] {
            on_the_queue.with_the_gpu.push_back(SubmissionBeingTimed {
                timestamps: timed.timestamps,
                made_for: timed.made_for.submitted(true),
                name: timed.name,
                submission,
                submitted_at,
            });
        }
    }

    /// Keep the timestamps of `timed`, which the queue did not take, for a later submission.
    pub(super) fn time_it_no_longer(&self, timed: SubmissionAboutToBeTimed) {
        let mut on_each_queue = self.queue_submissions_timed_for_a_recording.lock();
        if let Some(on_the_queue) = &mut on_each_queue[timed.queue.index()] {
            on_the_queue.idle.push(timed.timestamps);
        }
    }

    /// Record when each submission timed that has completed ran, without waiting for one.
    fn record_the_submissions_timed_that_completed(&self) {
        let mut on_each_queue = self.queue_submissions_timed_for_a_recording.lock();
        for (queue, on_the_queue) in [
            QueueARecordedPassRanOn::Graphics,
            QueueARecordedPassRanOn::Transfer,
            QueueARecordedPassRanOn::Compute,
        ]
        .into_iter()
        .zip(on_each_queue.iter_mut())
        {
            let Some(on_the_queue) = on_the_queue else {
                continue;
            };
            while on_the_queue.with_the_gpu.front().is_some_and(|oldest| {
                self.every_queue_submission_in_snapshot_has_completed(&oldest.submission)
                    .unwrap_or(false)
            }) {
                let Some(completed) = on_the_queue.with_the_gpu.pop_front() else {
                    break;
                };
                let ticks = on_the_queue.ticks;
                on_the_queue
                    .idle
                    .push(self.record_when_it_ran(completed, queue, ticks));
            }
        }
    }

    /// Record when `completed` ran, answering its timestamps for another submission. One whose time
    /// can't be told is counted lost by the recording.
    fn record_when_it_ran(
        &self,
        completed: SubmissionBeingTimed,
        queue: QueueARecordedPassRanOn,
        ticks: TicksOfAQueuesTimestamps,
    ) -> TimestampsAroundASubmission {
        let mut written = [0u64; TIMESTAMPS_AROUND_A_SUBMISSION as usize];
        // SAFETY: `written` holds as many u64s as are read, and is read back as they are.
        let read = unsafe {
            let size = std::mem::size_of_val(&written);
            self.device.get_query_pool_results(
                completed.timestamps.query_pool,
                0,
                TIMESTAMPS_AROUND_A_SUBMISSION,
                std::slice::from_raw_parts_mut(written.as_mut_ptr().cast::<u8>(), size),
                std::mem::size_of::<u64>() as vk::DeviceSize,
                vk::QueryResultFlags::_64,
            )
        };
        let ran = matches!(read, Ok(vk::SuccessCode::SUCCESS))
            .then(|| {
                self.gpu_timestamps_on_the_machines_clock(
                    &written.map(|ticks_written| ticks_written & ticks.valid_bits_mask),
                    ticks,
                    completed.submitted_at.elapsed(),
                )
            })
            .flatten();
        if let Some(ran) = ran {
            completed
                .made_for
                .record_its_passes(&WhenGraphicsPassesRan {
                    queue,
                    names: vec![completed.name.into()],
                    started_then_finished_at_ns: ran.at_ns,
                    clocks_off_by_at_most_ns: ran.off_by_at_most_ns,
                });
        }
        completed.timestamps
    }
}

impl ReadsTheGraphicsWorkItTimedForARecording for HostVulkanDevice {
    fn read_what_completes_within(&self, at_most: Duration) {
        let with_the_gpu = self
            .queue_submissions_timed_for_a_recording
            .lock()
            .iter()
            .flatten()
            .flat_map(|on_the_queue| &on_the_queue.with_the_gpu)
            .fold(HostVulkanQueueSubmissionsSnapshot::default(), |all, one| {
                all.covering_both(&one.submission)
            });
        if let Err(refusal) =
            self.wait_for_every_queue_submission_in_snapshot(&with_the_gpu, at_most)
        {
            tracing::warn!(%refusal, "a recording lacks when its last submissions ran");
        }
        self.record_the_submissions_timed_that_completed();
    }
}

#[cfg(test)]
mod tests;
