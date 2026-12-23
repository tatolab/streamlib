// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A completion timeline per engine queue, signaled by every engine queue
//! submission, so whether earlier GPU work has finished can be read without
//! a device-idle wait.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::{Error, Result};
use crate::vulkan::rhi::command_recording_and_sync::vulkan_sync::HostVulkanTimelineSemaphore;
#[cfg(test)]
use crate::vulkan::rhi::device::device_loss::loss_faked_under_test::this_threads_submissions_find_the_gpu_lost;
use crate::vulkan::rhi::device::device_loss::with_a_loss_noted;
use crate::vulkan::rhi::device::host_waits_on_gpu_work::HostWaitsOnGpuWorkTimed;

/// One of the engine device's queues, each owning a submission mutex and a
/// completion timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HostVulkanSubmissionQueue {
    Graphics,
    Transfer,
    Compute,
}

impl HostVulkanSubmissionQueue {
    pub(crate) const COUNT: usize = 3;
    const ALL: [Self; Self::COUNT] = [Self::Graphics, Self::Transfer, Self::Compute];

    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

/// The value each engine queue's completion timeline was last handed when
/// the snapshot was taken; zero for a queue nothing had been submitted to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HostVulkanQueueSubmissionsSnapshot {
    latest_submitted_value_per_queue: [u64; HostVulkanSubmissionQueue::COUNT],
}

impl HostVulkanQueueSubmissionsSnapshot {
    /// The snapshot naming `latest_submitted_value_per_queue` on each queue.
    pub(super) fn naming_on_each_queue(
        latest_submitted_value_per_queue: [u64; HostVulkanSubmissionQueue::COUNT],
    ) -> Self {
        Self {
            latest_submitted_value_per_queue,
        }
    }

    /// The value the snapshot names on each queue.
    pub(super) fn latest_submitted_value_per_queue(
        &self,
    ) -> [u64; HostVulkanSubmissionQueue::COUNT] {
        self.latest_submitted_value_per_queue
    }

    /// Whether the snapshot names no submission at all.
    #[cfg(test)]
    pub(crate) fn names_no_submission(&self) -> bool {
        self.latest_submitted_value_per_queue
            .iter()
            .all(|&value| value == 0)
    }

    /// A snapshot naming, on every queue this one names, a submission made
    /// after this one's, which no queue completion timeline has reached yet.
    #[cfg(test)]
    pub(crate) fn naming_a_later_submission_on_each_queue(&self) -> Self {
        let mut latest_submitted_value_per_queue = self.latest_submitted_value_per_queue;
        for value in latest_submitted_value_per_queue
            .iter_mut()
            .filter(|value| **value != 0)
        {
            *value += 1 << 32;
        }
        Self {
            latest_submitted_value_per_queue,
        }
    }

    /// Whichever of the two completes first: the one naming, on every queue,
    /// a submission no later than the other's; this one where neither does.
    pub(crate) fn the_one_completing_first(&self, other: &Self) -> Self {
        let other_is_no_later_anywhere = self
            .latest_submitted_value_per_queue
            .iter()
            .zip(other.latest_submitted_value_per_queue)
            .all(|(&value, other_value)| other_value <= value);
        if other_is_no_later_anywhere {
            *other
        } else {
            *self
        }
    }

    /// The value the snapshot names on `queue`.
    pub(crate) fn latest_submitted_value_on(&self, queue: HostVulkanSubmissionQueue) -> u64 {
        self.latest_submitted_value_per_queue[queue.index()]
    }

    /// The snapshot naming what this one does on the compute queue alone.
    pub(crate) fn on_the_compute_queue_alone(&self) -> Self {
        let mut on_the_compute_queue = Self::default();
        let compute = HostVulkanSubmissionQueue::Compute.index();
        on_the_compute_queue.latest_submitted_value_per_queue[compute] =
            self.latest_submitted_value_per_queue[compute];
        on_the_compute_queue
    }

    /// The later of the two snapshots on every queue.
    pub(crate) fn covering_both(&self, other: &Self) -> Self {
        let mut latest_submitted_value_per_queue = self.latest_submitted_value_per_queue;
        for (value, other_value) in latest_submitted_value_per_queue
            .iter_mut()
            .zip(other.latest_submitted_value_per_queue)
        {
            *value = (*value).max(other_value);
        }
        Self {
            latest_submitted_value_per_queue,
        }
    }
}

struct HostVulkanQueueSubmissionCompletionTimeline {
    timeline_semaphore: HostVulkanTimelineSemaphore,
    /// The value the latest successful submission to this queue signals.
    /// Advanced only under the queue's submission mutex, so it increases in
    /// submission order as the timeline's signal values must.
    latest_submitted_value: AtomicU64,
}

/// The per-queue completion timelines of one engine device.
pub(crate) struct HostVulkanQueueSubmissionCompletionTimelines {
    device: vulkanalia::Device,
    timeline_per_queue:
        [HostVulkanQueueSubmissionCompletionTimeline; HostVulkanSubmissionQueue::COUNT],
}

impl HostVulkanQueueSubmissionCompletionTimelines {
    /// One timeline per queue, each at zero. Work on different queues
    /// completes out of order, so a timeline shared between queues could be
    /// signaled below its current value.
    pub(crate) fn new(device: &vulkanalia::Device) -> Result<Self> {
        let create_timeline = || -> Result<HostVulkanQueueSubmissionCompletionTimeline> {
            Ok(HostVulkanQueueSubmissionCompletionTimeline {
                timeline_semaphore: HostVulkanTimelineSemaphore::new(device, 0)?,
                latest_submitted_value: AtomicU64::new(0),
            })
        };
        Ok(Self {
            device: device.clone(),
            timeline_per_queue: [create_timeline()?, create_timeline()?, create_timeline()?],
        })
    }

    /// `vkQueueSubmit2` with a signal of `submission_queue`'s completion
    /// timeline appended to the last submit's signal list, answering the
    /// snapshot that names this submission alone; an empty `submits` signals
    /// nothing and answers a snapshot naming no submission.
    ///
    /// # Safety
    /// The caller holds `submission_queue`'s submission mutex for the whole
    /// call, and `submits` satisfies `vkQueueSubmit2`'s valid usage.
    pub(crate) unsafe fn submit_signaling_completion_timeline(
        &self,
        submission_queue: HostVulkanSubmissionQueue,
        queue: vk::Queue,
        submits: &[vk::SubmitInfo2],
        fence: vk::Fence,
    ) -> Result<HostVulkanQueueSubmissionsSnapshot> {
        let Some(last_submit) = submits.last() else {
            return unsafe { self.queue_submit2_noting_a_loss(queue, submits, fence) }
                .map(|()| HostVulkanQueueSubmissionsSnapshot::default());
        };
        let completion_timeline = &self.timeline_per_queue[submission_queue.index()];
        let next_submitted_value = completion_timeline
            .latest_submitted_value
            .load(Ordering::Relaxed)
            + 1;

        let callers_signal_infos: &[vk::SemaphoreSubmitInfo] =
            if last_submit.signal_semaphore_info_count == 0 {
                &[]
            } else {
                // SAFETY: valid `vkQueueSubmit2` usage, which the caller
                // guarantees, makes this pointer address
                // `signal_semaphore_info_count` live `VkSemaphoreSubmitInfo`s.
                unsafe {
                    std::slice::from_raw_parts(
                        last_submit.signal_semaphore_infos,
                        last_submit.signal_semaphore_info_count as usize,
                    )
                }
            };
        let completion_timeline_signal = vk::SemaphoreSubmitInfo::builder()
            .semaphore(completion_timeline.timeline_semaphore.semaphore())
            .value(next_submitted_value)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .build();
        let signal_infos_with_completion_timeline_on_the_heap;
        let signal_infos_with_completion_timeline: &[vk::SemaphoreSubmitInfo] =
            if callers_signal_infos.is_empty() {
                std::slice::from_ref(&completion_timeline_signal)
            } else {
                signal_infos_with_completion_timeline_on_the_heap = callers_signal_infos
                    .iter()
                    .copied()
                    .chain(std::iter::once(completion_timeline_signal))
                    .collect::<Vec<_>>();
                &signal_infos_with_completion_timeline_on_the_heap
            };

        let mut last_submit_with_completion_signal = *last_submit;
        last_submit_with_completion_signal.signal_semaphore_info_count =
            signal_infos_with_completion_timeline.len() as u32;
        last_submit_with_completion_signal.signal_semaphore_infos =
            signal_infos_with_completion_timeline.as_ptr();
        if submits.len() == 1 {
            unsafe {
                self.queue_submit2_noting_a_loss(
                    queue,
                    std::slice::from_ref(&last_submit_with_completion_signal),
                    fence,
                )
            }?;
        } else {
            let mut submits_with_completion_signal = submits.to_vec();
            if let Some(last) = submits_with_completion_signal.last_mut() {
                *last = last_submit_with_completion_signal;
            }
            unsafe {
                self.queue_submit2_noting_a_loss(queue, &submits_with_completion_signal, fence)
            }?;
        }
        completion_timeline
            .latest_submitted_value
            .store(next_submitted_value, Ordering::Release);
        let mut latest_submitted_value_per_queue = [0; HostVulkanSubmissionQueue::COUNT];
        latest_submitted_value_per_queue[submission_queue.index()] = next_submitted_value;
        Ok(HostVulkanQueueSubmissionsSnapshot {
            latest_submitted_value_per_queue,
        })
    }

    /// `vkQueueSubmit2`, the GPU noted lost where it answers so.
    ///
    /// # Safety
    /// As [`Self::submit_signaling_completion_timeline`].
    unsafe fn queue_submit2_noting_a_loss(
        &self,
        queue: vk::Queue,
        submits: &[vk::SubmitInfo2],
        fence: vk::Fence,
    ) -> Result<()> {
        let hand_it_to_the_queue = || {
            #[cfg(test)]
            if this_threads_submissions_find_the_gpu_lost() {
                return Err(vk::ErrorCode::DEVICE_LOST);
            }
            unsafe { self.device.queue_submit2(queue, submits, fence) }
        };
        with_a_loss_noted(hand_it_to_the_queue())
            .map_err(|e| Error::GpuError(format!("queue_submit2 failed: {e}")))
    }

    /// The latest successful submission on every queue.
    pub(crate) fn snapshot_of_submissions_made_so_far(&self) -> HostVulkanQueueSubmissionsSnapshot {
        let mut latest_submitted_value_per_queue = [0; HostVulkanSubmissionQueue::COUNT];
        for submission_queue in HostVulkanSubmissionQueue::ALL {
            latest_submitted_value_per_queue[submission_queue.index()] = self.timeline_per_queue
                [submission_queue.index()]
            .latest_submitted_value
            .load(Ordering::Acquire);
        }
        HostVulkanQueueSubmissionsSnapshot {
            latest_submitted_value_per_queue,
        }
    }

    /// The waits that hold a submission to `waiting_queue` back until every
    /// submission `snapshot` names on another queue has completed, one that
    /// has already left out. What `waiting_queue` was handed before is ahead
    /// of the submission on it in any case.
    pub(crate) fn waits_for_the_other_queues_submissions(
        &self,
        waiting_queue: HostVulkanSubmissionQueue,
        snapshot: &HostVulkanQueueSubmissionsSnapshot,
    ) -> Result<Vec<vk::SemaphoreSubmitInfo>> {
        let mut waits = Vec::new();
        for submission_queue in HostVulkanSubmissionQueue::ALL {
            let value = snapshot.latest_submitted_value_on(submission_queue);
            if submission_queue == waiting_queue || value == 0 {
                continue;
            }
            let timeline = &self.timeline_per_queue[submission_queue.index()].timeline_semaphore;
            if timeline.current_value()? < value {
                waits.push(
                    vk::SemaphoreSubmitInfo::builder()
                        .semaphore(timeline.semaphore())
                        .value(value)
                        .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                        .build(),
                );
            }
        }
        Ok(waits)
    }

    /// Whether every submission the snapshot names has completed, without
    /// blocking.
    pub(crate) fn every_submission_in_snapshot_has_completed(
        &self,
        snapshot: &HostVulkanQueueSubmissionsSnapshot,
    ) -> Result<bool> {
        for submission_queue in HostVulkanSubmissionQueue::ALL {
            let submitted_value =
                snapshot.latest_submitted_value_per_queue[submission_queue.index()];
            if submitted_value == 0 {
                continue;
            }
            let completed_value = self.timeline_per_queue[submission_queue.index()]
                .timeline_semaphore
                .current_value()?;
            if completed_value < submitted_value {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Block until every submission the snapshot names has completed or
    /// `timeout` passes; `Ok(false)` on timeout.
    pub(crate) fn wait_for_every_submission_in_snapshot(
        &self,
        snapshot: &HostVulkanQueueSubmissionsSnapshot,
        timeout: Duration,
    ) -> Result<bool> {
        let mut semaphores = Vec::with_capacity(HostVulkanSubmissionQueue::COUNT);
        let mut values = Vec::with_capacity(HostVulkanSubmissionQueue::COUNT);
        for submission_queue in HostVulkanSubmissionQueue::ALL {
            let submitted_value =
                snapshot.latest_submitted_value_per_queue[submission_queue.index()];
            if submitted_value == 0 {
                continue;
            }
            semaphores.push(
                self.timeline_per_queue[submission_queue.index()]
                    .timeline_semaphore
                    .semaphore(),
            );
            values.push(submitted_value);
        }
        if semaphores.is_empty() {
            return Ok(true);
        }
        let wait_info = vk::SemaphoreWaitInfo::builder()
            .flags(vk::SemaphoreWaitFlags::empty())
            .semaphores(&semaphores)
            .values(&values)
            .build();
        let timeout_ns = u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX);
        let outcome = unsafe { self.device.wait_semaphores_timed(&wait_info, timeout_ns) }
            .map_err(|e| {
                Error::GpuError(format!(
                    "vkWaitSemaphores on the queue completion timelines: {e}"
                ))
            })?;
        Ok(outcome != vk::SuccessCode::TIMEOUT)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use vulkanalia::prelude::v1_4::*;
    use vulkanalia::vk;

    use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore, RhiCommandRecorder};

    use super::HostVulkanQueueSubmissionsSnapshot;

    fn test_device() -> Option<Arc<HostVulkanDevice>> {
        match HostVulkanDevice::new() {
            Ok(device) => Some(device),
            Err(error) => {
                tracing::warn!("skipping — no Vulkan device available: {error}");
                None
            }
        }
    }

    /// Of two submissions running on one queue, the earlier completes first;
    /// of two each later on a queue of its own, neither is known to, and the
    /// first is kept.
    #[test]
    fn the_submission_completing_first_is_the_one_no_later_on_any_queue() {
        let on_the_graphics_queue = |value| HostVulkanQueueSubmissionsSnapshot {
            latest_submitted_value_per_queue: [value, 0, 0],
        };
        let on_the_compute_queue = |value| HostVulkanQueueSubmissionsSnapshot {
            latest_submitted_value_per_queue: [0, 0, value],
        };
        assert_eq!(
            on_the_graphics_queue(7).the_one_completing_first(&on_the_graphics_queue(4)),
            on_the_graphics_queue(4)
        );
        assert_eq!(
            on_the_graphics_queue(4).the_one_completing_first(&on_the_graphics_queue(7)),
            on_the_graphics_queue(4)
        );
        assert_eq!(
            on_the_graphics_queue(4).the_one_completing_first(&on_the_compute_queue(2)),
            on_the_graphics_queue(4)
        );
    }

    /// A submission to another queue waits for the compute queue's part of
    /// what was submitted so far, and for nothing where it was handed nothing.
    #[test]
    fn a_snapshot_on_the_compute_queue_alone_names_no_other_queue() {
        let on_every_queue = HostVulkanQueueSubmissionsSnapshot {
            latest_submitted_value_per_queue: [7, 5, 3],
        };
        assert_eq!(
            on_every_queue.on_the_compute_queue_alone(),
            HostVulkanQueueSubmissionsSnapshot {
                latest_submitted_value_per_queue: [0, 0, 3],
            }
        );
        let beside_it = HostVulkanQueueSubmissionsSnapshot {
            latest_submitted_value_per_queue: [7, 5, 0],
        };
        assert!(beside_it.on_the_compute_queue_alone().names_no_submission());
    }

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_queue_submission_snapshot_completes_once_its_recorders_fence_was_waited() {
        let Some(device) = test_device() else {
            return;
        };
        let empty_snapshot = HostVulkanQueueSubmissionsSnapshot::default();
        assert!(empty_snapshot.names_no_submission());
        assert!(
            device
                .every_queue_submission_in_snapshot_has_completed(&empty_snapshot)
                .expect("reading an empty snapshot")
        );
        assert!(
            device
                .wait_for_every_queue_submission_in_snapshot(&empty_snapshot, Duration::ZERO)
                .expect("waiting on an empty snapshot")
        );

        let mut recorder =
            RhiCommandRecorder::new(&device, "queue-submission-snapshot-test").expect("recorder");
        recorder.begin().expect("begin");
        recorder.submit().expect("submit");
        let snapshot_after_submit = device.snapshot_of_queue_submissions_made_so_far();
        assert!(
            !snapshot_after_submit.names_no_submission(),
            "a recorder submit must advance its queue's completion timeline"
        );
        recorder.wait_for_completion().expect("recorder fence wait");
        // A driver may signal the fence before the completion timeline value
        // the same submit signals is readable on the host: lavapipe does so
        // under CPU load. The timeline's own wait is what the snapshot promises.
        assert!(
            device
                .wait_for_every_queue_submission_in_snapshot(
                    &snapshot_after_submit,
                    Duration::from_secs(5)
                )
                .expect("waiting on the snapshot"),
            "the recorder's submission ran, so the submission the snapshot names completed"
        );
        assert!(
            device
                .every_queue_submission_in_snapshot_has_completed(&snapshot_after_submit)
                .expect("reading the snapshot"),
            "a snapshot whose wait returned reads completed"
        );
    }

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_queue_submission_snapshot_reads_incomplete_until_its_gated_submission_runs() {
        let Some(device) = test_device() else {
            return;
        };
        let host_signaled_gate =
            HostVulkanTimelineSemaphore::new(device.device(), 0).expect("gate timeline");
        let gate_wait = [vk::SemaphoreSubmitInfo::builder()
            .semaphore(host_signaled_gate.semaphore())
            .value(1)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .build()];
        let callers_own_signal_timeline =
            HostVulkanTimelineSemaphore::new(device.device(), 0).expect("caller's timeline");
        let callers_own_signal = [vk::SemaphoreSubmitInfo::builder()
            .semaphore(callers_own_signal_timeline.semaphore())
            .value(7)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .build()];

        let mut recorder = RhiCommandRecorder::new(&device, "gated-queue-submission-snapshot-test")
            .expect("recorder");
        recorder.begin().expect("begin");
        recorder
            .host_inner_mut()
            .submit_with_semaphores(&gate_wait, &callers_own_signal)
            .expect("gated submit");
        let snapshot_of_gated_submission = device.snapshot_of_queue_submissions_made_so_far();

        let completed_while_gated =
            device.every_queue_submission_in_snapshot_has_completed(&snapshot_of_gated_submission);
        let bounded_wait_while_gated = device.wait_for_every_queue_submission_in_snapshot(
            &snapshot_of_gated_submission,
            Duration::from_millis(20),
        );

        host_signaled_gate.signal_host(1).expect("open the gate");
        let bounded_wait_after_gate_opened = device.wait_for_every_queue_submission_in_snapshot(
            &snapshot_of_gated_submission,
            Duration::from_secs(5),
        );
        recorder.wait_for_completion().expect("recorder fence wait");

        assert!(
            !completed_while_gated.expect("reading the gated snapshot"),
            "a submission still waiting on its gate must read incomplete"
        );
        assert!(
            !bounded_wait_while_gated.expect("bounded wait while gated"),
            "the bounded wait must time out while the gate is shut"
        );
        assert!(
            bounded_wait_after_gate_opened.expect("bounded wait after the gate opened"),
            "the bounded wait must complete once the gate opens"
        );
        assert!(
            device
                .every_queue_submission_in_snapshot_has_completed(&snapshot_of_gated_submission)
                .expect("reading the snapshot after completion")
        );
        assert_eq!(
            callers_own_signal_timeline
                .current_value()
                .expect("caller's timeline value"),
            7,
            "the caller's own signal must survive the appended completion signal"
        );
        if let Some(validation_counts) = device.validation_layer_message_counts() {
            assert_eq!(
                validation_counts.error_count, 0,
                "the appended completion signal must be valid usage"
            );
        }
    }
}
