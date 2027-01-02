// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::{Error, Result};
use crate::vulkan::rhi::WorkKnownWhileRecording;
use crate::vulkan::rhi::command_recording_and_sync::vulkan_queue_submission_completion::{
    HostVulkanQueueSubmissionCompletionTimelines, HostVulkanQueueSubmissionsSnapshot,
    HostVulkanSubmissionQueue,
};
use crate::vulkan::rhi::command_recording_and_sync::vulkan_sync::HostVulkanTimelineSemaphore;
use crate::vulkan::rhi::device::device_loss;
use crate::vulkan::rhi::device::host_waits_on_gpu_work::{
    HostWaitsOnGpuWorkTimed, timed_as_a_host_wait,
};
use crate::vulkan::rhi::device::whose_work_a_queue_submission_carries::{
    locked_recording_the_wait, note_a_queue_submission,
};

use super::queue_submissions_timed_for_a_recording::has_work;
use super::{HostVulkanDevice, HowARecordingTimesASubmission, WhatASubmissionUses};

/// What a holder of a timeline answers once it was asked for the signal it
/// owes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhetherToAskForWhatIsOwedAgain {
    /// It owes a signal still, or the queue is not done with the one it made.
    AskAgain,
    Done,
}

/// A holder of a timeline that owes its readers a signal the queue refused.
pub(crate) trait OwesATimelineSignal: Send + Sync {
    /// Signal what is owed where that can be done now, without blocking on the
    /// GPU. A lost GPU leaves nothing owed.
    fn signal_what_it_owes(&self) -> WhetherToAskForWhatIsOwedAgain;
}

impl HostVulkanDevice {
    // ---- Thread-safe queue submission ----
    //
    // Vulkan requires external synchronization for vkQueueSubmit on the same
    // VkQueue from multiple threads. NVIDIA's driver also has internal
    // thread-safety issues during concurrent device-level operations.
    // These methods acquire per-queue mutexes before submitting.

    /// Which of this device's queues a handle is; `None` for a handle this
    /// device never handed out. Aliased handles resolve to the first match.
    fn submission_queue_for(&self, queue: vk::Queue) -> Option<HostVulkanSubmissionQueue> {
        if queue == self.queue {
            Some(HostVulkanSubmissionQueue::Graphics)
        } else if queue == self.transfer_queue {
            Some(HostVulkanSubmissionQueue::Transfer)
        } else if self.compute_queue == Some(queue) {
            Some(HostVulkanSubmissionQueue::Compute)
        } else {
            None
        }
    }

    /// Look up the mutex that guards a given queue handle.
    fn mutex_for_queue(&self, queue: vk::Queue) -> &Mutex<()> {
        match self.submission_queue_for(queue) {
            Some(HostVulkanSubmissionQueue::Graphics) | None => &self.graphics_queue_mutex,
            Some(HostVulkanSubmissionQueue::Transfer) => &self.transfer_queue_mutex,
            Some(HostVulkanSubmissionQueue::Compute) => &self.compute_queue_mutex,
        }
    }

    /// Submit command buffers to a queue with per-queue mutex
    /// synchronization, signaling that queue's completion timeline after
    /// the last submit. A queue this device did not hand out is refused:
    /// no completion timeline would record its work, so the shared pools
    /// could free memory it still names.
    pub unsafe fn submit_to_queue(
        &self,
        queue: vk::Queue,
        submits: &[vk::SubmitInfo2],
        fence: vk::Fence,
    ) -> Result<()> {
        unsafe { self.submit_to_queue_as("other graphics work", queue, submits, fence) }.map(|_| ())
    }

    /// [`Self::submit_to_queue`] of what a recording of the project it is for
    /// calls `named`, answering the snapshot that names this
    /// submission alone, for a caller that waits on its own work rather than
    /// on a fence.
    pub(crate) unsafe fn submit_to_queue_as(
        &self,
        named: &str,
        queue: vk::Queue,
        submits: &[vk::SubmitInfo2],
        fence: vk::Fence,
    ) -> Result<HostVulkanQueueSubmissionsSnapshot> {
        unsafe {
            self.submit_known_work_to_queue_as(
                named,
                WorkKnownWhileRecording::default(),
                queue,
                submits,
                fence,
            )
        }
    }

    /// [`Self::submit_to_queue_as`] of work a recording of a project says `work_known` of.
    pub(crate) unsafe fn submit_known_work_to_queue_as(
        &self,
        named: &str,
        work_known: WorkKnownWhileRecording,
        queue: vk::Queue,
        submits: &[vk::SubmitInfo2],
        fence: vk::Fence,
    ) -> Result<HostVulkanQueueSubmissionsSnapshot> {
        let Some(submission_queue) = self.submission_queue_for(queue) else {
            return Err(Error::GpuError(format!(
                "queue submission to {queue:?}, a queue this device did not hand out"
            )));
        };
        unsafe {
            self.submit_to_queue_beside_the_other_queues(
                submission_queue,
                submits,
                fence,
                WhatASubmissionUses::Unsaid,
                HowARecordingTimesASubmission::AsOneSlice { named, work_known },
            )
        }
    }

    /// [`Self::submit_to_queue_as`] of a submission saying `what_it_uses`,
    /// which the first batch waits for on the other queues, and
    /// `how_a_recording_times_it`.
    pub(crate) unsafe fn submit_to_queue_beside_the_other_queues(
        &self,
        submission_queue: HostVulkanSubmissionQueue,
        submits: &[vk::SubmitInfo2],
        fence: vk::Fence,
        what_it_uses: WhatASubmissionUses<'_>,
        how_a_recording_times_it: HowARecordingTimesASubmission<'_>,
    ) -> Result<HostVulkanQueueSubmissionsSnapshot> {
        let queue = match submission_queue {
            HostVulkanSubmissionQueue::Graphics => self.queue,
            HostVulkanSubmissionQueue::Transfer => self.transfer_queue,
            HostVulkanSubmissionQueue::Compute => self.compute_queue.ok_or_else(|| {
                Error::GpuError(
                    "queue submission to the compute queue of a device with none beside its \
                     graphics queue"
                        .into(),
                )
            })?,
        };
        let Some(completion_timelines) = self.queue_submission_completion_timelines.as_ref() else {
            return Err(Error::GpuError(
                "queue submission to a device whose queue completion timelines are already \
                 destroyed"
                    .into(),
            ));
        };
        let timed = if submits.iter().any(has_work) {
            self.time_a_submission_for_a_recording(submission_queue, how_a_recording_times_it)
        } else {
            None
        };
        let named = how_a_recording_times_it.named();
        let _lock = locked_recording_the_wait(
            match submission_queue {
                HostVulkanSubmissionQueue::Graphics => "the graphics queue",
                HostVulkanSubmissionQueue::Transfer => "the transfer queue",
                HostVulkanSubmissionQueue::Compute => "the compute queue",
            },
            self.mutex_for_queue(queue),
        );
        let _beside_each_other = self.compute_queue.map(|_| {
            locked_recording_the_wait(
                "submissions on every queue",
                &self.submissions_beside_each_other,
            )
        });
        let waits =
            self.waits_on_the_other_queues(completion_timelines, submission_queue, what_it_uses);
        // SAFETY: the caller answers for `submits` being valid.
        let waits_of_the_first = submits
            .first()
            .and_then(|first| unsafe { waits.with_those_of(first) });
        let submits_waiting;
        let submits = match &waits_of_the_first {
            None => submits,
            Some(waits_of_the_first) => {
                let mut waiting = submits.to_vec();
                waiting[0].wait_semaphore_info_count = waits_of_the_first.len() as u32;
                waiting[0].wait_semaphore_infos = waits_of_the_first.as_ptr();
                submits_waiting = waiting;
                &submits_waiting
            }
        };
        // SAFETY: the caller answers for `submits` being valid.
        let with_timestamps_around = timed
            .as_ref()
            .map(|timed| unsafe { timed.command_buffers_with_the_timestamps_around(submits) });
        let submits_timed;
        let submits = match &with_timestamps_around {
            None => submits,
            Some(command_buffers) => {
                submits_timed = submits
                    .iter()
                    .zip(command_buffers)
                    .map(|(submit, command_buffers)| vk::SubmitInfo2 {
                        command_buffer_info_count: command_buffers.len() as u32,
                        command_buffer_infos: command_buffers.as_ptr(),
                        ..*submit
                    })
                    .collect::<Vec<_>>();
                &submits_timed
            }
        };
        let submitted_at = Instant::now();
        let submitted = unsafe {
            completion_timelines.submit_signaling_completion_timeline(
                submission_queue,
                queue,
                submits,
                fence,
            )
        };
        match (timed, &submitted) {
            (Some(timed), Ok(submission)) => {
                self.read_once_it_completes(timed, *submission, submitted_at);
            }
            (Some(timed), Err(_)) => self.time_it_no_longer(timed),
            (None, _) => {}
        }
        let this_submission = submitted?;
        if !submits.is_empty() {
            self.note_what_the_other_queues_wait_for(
                submission_queue,
                &waits,
                what_it_uses,
                &this_submission,
            );
        }
        let made_before = self.queue_submission_count.fetch_add(1, Ordering::Relaxed);
        note_a_queue_submission(made_before + 1, named, submitted_at.elapsed());
        Ok(this_submission)
    }

    /// Have the graphics queue signal `value` on `timeline` with no work of
    /// its own, once everything submitted to the queue before it completed and
    /// the timeline reached `once_reached`, a value already submitted to any
    /// queue. The caller keeps `timeline` until the submission answered
    /// completes: the queue may still be using the semaphore as it reaches
    /// `value`.
    pub(crate) fn submit_a_timeline_signal_with_no_work(
        &self,
        timeline: &HostVulkanTimelineSemaphore,
        value: u64,
        once_reached: Option<u64>,
    ) -> Result<HostVulkanQueueSubmissionsSnapshot> {
        let on_the_timeline = |value| {
            vk::SemaphoreSubmitInfo::builder()
                .semaphore(timeline.semaphore())
                .value(value)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .build()
        };
        let waits: Vec<_> = once_reached.into_iter().map(on_the_timeline).collect();
        let signals = [on_the_timeline(value)];
        let submit = vk::SubmitInfo2::builder()
            .wait_semaphore_infos(&waits)
            .signal_semaphore_infos(&signals)
            .build();
        // SAFETY: the infos `submit` points at outlive the call, and it names
        // no command buffer.
        unsafe {
            self.submit_to_queue_as("timeline signal", self.queue, &[submit], vk::Fence::null())
        }
    }

    /// Have what `owes` signaled, by whoever next calls
    /// [`Self::signal_every_timeline_value_owed`].
    pub(crate) fn have_what_is_owed_signaled(&self, owes: Arc<dyn OwesATimelineSignal>) {
        self.timeline_signals_owed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(owes);
    }

    /// Signal every timeline value owed that can be signaled by now, without
    /// blocking on the GPU, keeping the rest owed. Refused where the GPU is
    /// lost.
    pub(crate) fn signal_every_timeline_value_owed(&self) -> Result<()> {
        let hold_what_is_owed = || {
            self.timeline_signals_owed
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        // Let go of before anything is signaled: a value given up meanwhile
        // holds its timeline as it is added here.
        let mut owed = std::mem::take(&mut *hold_what_is_owed());
        if !owed.is_empty() {
            owed.retain(|owes| {
                owes.signal_what_it_owes() == WhetherToAskForWhatIsOwedAgain::AskAgain
            });
            hold_what_is_owed().append(&mut owed);
        }
        self.refuse_where_it_is_lost()
    }

    /// [`device_loss::refuse_where_the_gpu_is_lost`], the device being the
    /// process's one.
    pub(crate) fn refuse_where_it_is_lost(&self) -> Result<()> {
        device_loss::refuse_where_the_gpu_is_lost()
    }

    /// The latest submission made so far on every queue of this device.
    pub(crate) fn snapshot_of_queue_submissions_made_so_far(
        &self,
    ) -> HostVulkanQueueSubmissionsSnapshot {
        self.queue_submission_completion_timelines
            .as_ref()
            .map(HostVulkanQueueSubmissionCompletionTimelines::snapshot_of_submissions_made_so_far)
            .unwrap_or_default()
    }

    /// Whether every queue submission the snapshot names has completed,
    /// read without blocking.
    pub(crate) fn every_queue_submission_in_snapshot_has_completed(
        &self,
        snapshot: &HostVulkanQueueSubmissionsSnapshot,
    ) -> Result<bool> {
        match self.queue_submission_completion_timelines.as_ref() {
            Some(completion_timelines) => {
                completion_timelines.every_submission_in_snapshot_has_completed(snapshot)
            }
            None => Ok(true),
        }
    }

    /// Block until every queue submission the snapshot names has completed
    /// or `timeout` passes; `Ok(false)` on timeout.
    pub(crate) fn wait_for_every_queue_submission_in_snapshot(
        &self,
        snapshot: &HostVulkanQueueSubmissionsSnapshot,
        timeout: std::time::Duration,
    ) -> Result<bool> {
        match self.queue_submission_completion_timelines.as_ref() {
            Some(completion_timelines) => {
                completion_timelines.wait_for_every_submission_in_snapshot(snapshot, timeout)
            }
            None => Ok(true),
        }
    }

    /// Block until `fences` signal, counting the stall.
    ///
    /// The counted seam for work that trades submissions for stalls: batching N
    /// dispatches into one recording is a claim about how many times the caller
    /// blocks, and this is where that is observable rather than inferred from
    /// elapsed time. Routed through by every
    /// [`RhiCommandRecorder`](crate::vulkan::rhi::RhiCommandRecorder) drain and by
    /// [`VulkanComputeKernel::dispatch`](crate::vulkan::rhi::VulkanComputeKernel::dispatch);
    /// the engine's other fence waits are timed, as this one is, and not
    /// counted, so a reading is only about a batch when nothing else on this
    /// device is recording.
    ///
    /// `waited_by` takes `format_args!` so the caller's label is rendered only
    /// when the wait actually fails — this sits on the per-frame path.
    pub fn wait_for_fences_blocking_counted(
        &self,
        fences: &[vk::Fence],
        waited_by: std::fmt::Arguments<'_>,
    ) -> Result<()> {
        self.counted_host_waits_on_gpu_work_count
            .fetch_add(1, Ordering::Relaxed);
        unsafe { self.device.wait_for_every_fence_timed(fences, u64::MAX) }
            .map(|_| ())
            .map_err(|e| Error::GpuError(format!("{waited_by}: wait_for_fences: {e}")))
    }

    /// Block until every queue submission `snapshot` names has completed or
    /// `longest_wait` passes, counting the stall as
    /// [`Self::wait_for_fences_blocking_counted`] does; `Ok(false)` when the
    /// wait ran out first.
    pub(crate) fn wait_for_queue_submissions_blocking_counted_at_most(
        &self,
        snapshot: &HostVulkanQueueSubmissionsSnapshot,
        longest_wait: std::time::Duration,
        waited_by: std::fmt::Arguments<'_>,
    ) -> Result<bool> {
        self.counted_host_waits_on_gpu_work_count
            .fetch_add(1, Ordering::Relaxed);
        self.wait_for_every_queue_submission_in_snapshot(snapshot, longest_wait)
            .map_err(|e| Error::GpuError(format!("{waited_by}: {e}")))
    }

    /// Every `vkQueueSubmit2` this device has made.
    pub fn queue_submission_count(&self) -> usize {
        self.queue_submission_count.load(Ordering::Relaxed)
    }

    /// Waits made through [`Self::wait_for_fences_blocking_counted`] and
    /// [`Self::wait_for_queue_submissions_blocking_counted_at_most`].
    pub fn counted_host_waits_on_gpu_work_count(&self) -> usize {
        self.counted_host_waits_on_gpu_work_count
            .load(Ordering::Relaxed)
    }

    /// `vkDeviceWaitIdle` with the threading discipline the Vulkan spec
    /// requires. Per the spec, `vkDeviceWaitIdle` is externally
    /// synchronized over **every `VkQueue` the device owns** — calling
    /// it concurrently with `vkQueueSubmit2` / `vkQueuePresentKHR` on
    /// any of those queues trips
    /// `UNASSIGNED-Threading-MultipleThreads-Write`. Acquires all
    /// per-queue mutexes (in a fixed lock order so there's no deadlock
    /// against [`Self::submit_to_queue`] / [`Self::present_to_queue`],
    /// each of which takes only a single queue mutex) before calling through.
    ///
    /// Every in-tree consumer should reach `vkDeviceWaitIdle` through
    /// this helper, not raw `self.device().device_wait_idle()`.
    pub fn wait_idle(&self) -> Result<()> {
        // Fixed lock order: graphics → transfer → compute. `submit_to_queue` / `present_to_queue`
        // only ever take ONE queue mutex, so any order here is deadlock-
        // safe against them; this order matches struct-field declaration
        // for readability.
        let _g = self
            .graphics_queue_mutex
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _t = self
            .transfer_queue_mutex
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _c = self
            .compute_queue_mutex
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let waited = timed_as_a_host_wait(|| unsafe { self.device.device_wait_idle() });
        device_loss::refused_where_the_gpu_is_lost(waited)
            .map_err(|e| Error::GpuError(format!("device_wait_idle failed: {e}")))
    }
}
