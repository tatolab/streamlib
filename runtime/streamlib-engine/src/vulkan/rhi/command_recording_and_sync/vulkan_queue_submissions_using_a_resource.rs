// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The queue submissions that used one GPU resource: a kernel whose pipeline
//! and descriptor sets they recorded, or an acceleration structure a trace
//! they submitted reads. A resource is destroyed once those submissions alone
//! have completed, so letting one go never waits for the rest of the device's
//! work, nor holds a queue's submission lock while it waits.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

#[cfg(test)]
use parking_lot::Mutex;

use super::vulkan_queue_submission_completion::HostVulkanSubmissionQueue;
use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanQueueSubmissionsSnapshot};

/// The longest destroying a resource waits for the submissions that used it:
/// the longest any wait on a batch's submission lasts, and the longest a
/// context's holds wait when it is let go of. A submission running longer is
/// taken for a hung GPU, and the resource is leaked rather than freed under it.
pub(crate) const LONGEST_A_RESOURCE_WAITS_FOR_ITS_SUBMISSIONS_WHEN_DESTROYED: Duration =
    streamlib_consumer_rhi::LONGEST_A_READ_WAITS_FOR_ITS_PRODUCERS_WRITE;

/// One device's account of the resources it destroys once their submissions
/// complete.
#[derive(Debug, Default)]
pub(crate) struct ResourcesDestroyedOnceTheirSubmissionsComplete {
    /// How many were leaked rather than freed under the GPU. A tally read by
    /// tests alone, ordering nothing else.
    leaked_count: AtomicUsize,
    /// The bound a test set in place of
    /// [`LONGEST_A_RESOURCE_WAITS_FOR_ITS_SUBMISSIONS_WHEN_DESTROYED`].
    #[cfg(test)]
    longest_wait_a_test_set: Mutex<Option<Duration>>,
}

impl ResourcesDestroyedOnceTheirSubmissionsComplete {
    /// The longest a resource waits for its submissions when destroyed.
    fn longest_wait(&self) -> Duration {
        #[cfg(test)]
        if let Some(longest_wait) = *self.longest_wait_a_test_set.lock() {
            return longest_wait;
        }
        LONGEST_A_RESOURCE_WAITS_FOR_ITS_SUBMISSIONS_WHEN_DESTROYED
    }

    /// How many resources were leaked rather than freed under the GPU.
    #[cfg(test)]
    pub(crate) fn leaked_count(&self) -> usize {
        self.leaked_count.load(Ordering::Relaxed)
    }

    /// Have every destruction wait at most `longest_wait` for its submissions
    /// until the returned bound is dropped, then the engine's own bound again.
    #[cfg(test)]
    pub(crate) fn wait_at_most(&self, longest_wait: Duration) -> DestructionsWaitAtMost<'_> {
        *self.longest_wait_a_test_set.lock() = Some(longest_wait);
        DestructionsWaitAtMost { destroyed: self }
    }
}

/// A shorter bound a test set on how long a destruction waits; dropping it
/// puts the engine's own bound back, even when the test panics.
#[cfg(test)]
#[must_use = "the bound is the engine's own again as soon as this is dropped"]
pub(crate) struct DestructionsWaitAtMost<'device> {
    destroyed: &'device ResourcesDestroyedOnceTheirSubmissionsComplete,
}

#[cfg(test)]
impl Drop for DestructionsWaitAtMost<'_> {
    fn drop(&mut self) {
        *self.destroyed.longest_wait_a_test_set.lock() = None;
    }
}

/// The latest submission on each engine queue that used one resource.
#[derive(Debug, Default)]
pub(crate) struct HostVulkanQueueSubmissionsUsingAResource {
    /// The latest completion-timeline value noted on each queue. Each only
    /// rises; a submission is noted after it is made, so the value it names
    /// is published with its submission already done.
    latest_submitted_value_per_queue: [AtomicU64; HostVulkanSubmissionQueue::COUNT],
}

/// A resource whose submissions had not all completed within the wait, or
/// whose completion could not be read: it, and what its GPU work still reads,
/// are leaked rather than freed under the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ItIsLeakedRatherThanFreedUnderTheGpu;

impl HostVulkanQueueSubmissionsUsingAResource {
    /// Note `submission` as one that used the resource.
    pub(crate) fn note_a_submission_using_it(
        &self,
        submission: &HostVulkanQueueSubmissionsSnapshot,
    ) {
        for (latest, value) in self
            .latest_submitted_value_per_queue
            .iter()
            .zip(submission.latest_submitted_value_per_queue())
        {
            latest.fetch_max(value, Ordering::Release);
        }
    }

    /// The latest submission on each queue that used the resource so far.
    pub(crate) fn every_submission_using_it(&self) -> HostVulkanQueueSubmissionsSnapshot {
        HostVulkanQueueSubmissionsSnapshot::naming_on_each_queue(
            self.latest_submitted_value_per_queue
                .each_ref()
                .map(|latest| latest.load(Ordering::Acquire)),
        )
    }

    /// Block until every submission that used the resource has completed, on
    /// the queues' completion timelines alone: no queue's submission lock is
    /// taken, so every other submission goes on meanwhile. Hands back
    /// `what_its_gpu_work_reads`, the resources those submissions read that it
    /// owns, to be let go of once the resource is destroyed.
    ///
    /// Waits at most [`LONGEST_A_RESOURCE_WAITS_FOR_ITS_SUBMISSIONS_WHEN_DESTROYED`];
    /// past it, or where completion cannot be read, the resource is counted
    /// leaked on `device` and logged, naming it `what_is_destroyed`, and
    /// `what_its_gpu_work_reads` is leaked with it, so nothing it owns is freed
    /// under the GPU, nor waits on the same hung work again.
    #[must_use = "a resource whose GPU work did not complete must not be destroyed"]
    pub(crate) fn wait_before_it_is_destroyed<WhatItsGpuWorkReads>(
        &self,
        device: &HostVulkanDevice,
        what_is_destroyed: std::fmt::Arguments<'_>,
        what_its_gpu_work_reads: WhatItsGpuWorkReads,
    ) -> Result<WhatItsGpuWorkReads, ItIsLeakedRatherThanFreedUnderTheGpu> {
        let destroyed = &device.resources_destroyed_once_their_submissions_complete;
        let longest_wait = destroyed.longest_wait();
        let submissions = self.every_submission_using_it();
        let why_it_is_leaked = match device
            .wait_for_every_queue_submission_in_snapshot(&submissions, longest_wait)
        {
            Ok(true) => return Ok(what_its_gpu_work_reads),
            Ok(false) => format!("GPU work using it did not complete within {longest_wait:?}"),
            Err(unreadable) => {
                format!("whether the GPU work using it completed could not be read: {unreadable}")
            }
        };
        std::mem::forget(what_its_gpu_work_reads);
        destroyed.leaked_count.fetch_add(1, Ordering::Relaxed);
        tracing::error!(
            "{what_is_destroyed} was let go of, and {why_it_is_leaked}; it is leaked rather than \
             freed under the GPU"
        );
        Err(ItIsLeakedRatherThanFreedUnderTheGpu)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::vulkan::rhi::{HostVulkanTimelineSemaphore, RhiCommandRecorder};

    /// A resource whose submission is held back on the GPU past the wait is
    /// leaked, and counted on its device where a test reads it; once the
    /// submission has run, the same resource may be destroyed, and nothing
    /// more is counted.
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_resource_whose_submission_outlasts_the_wait_is_leaked_and_counted() {
        let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
        let gate = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
        let mut recorder = RhiCommandRecorder::new(&device, "held back").expect("a recorder");
        recorder.begin().expect("begin");
        recorder
            .host_inner_mut()
            .submit_waiting_and_signaling_timeline(Some((&gate, 1)), None)
            .expect("the submission is held back");
        let used = HostVulkanQueueSubmissionsUsingAResource::default();
        used.note_a_submission_using_it(&recorder.latest_submission());
        let destroyed = &device.resources_destroyed_once_their_submissions_complete;
        let leaked_before = destroyed.leaked_count();

        let while_held = {
            let _bound = destroyed.wait_at_most(Duration::from_millis(50));
            used.wait_before_it_is_destroyed(&device, format_args!("a resource"), ())
        };
        let leaked_while_held = destroyed.leaked_count() - leaked_before;
        gate.signal_host(1).expect("the submission is let go");
        let once_run = {
            let _bound = destroyed.wait_at_most(Duration::from_secs(10));
            used.wait_before_it_is_destroyed(&device, format_args!("a resource"), ())
        };
        let leaked_once_run = destroyed.leaked_count() - leaked_before;
        recorder
            .wait_for_completion()
            .expect("the submission completes");

        assert_eq!(
            (while_held, leaked_while_held),
            (Err(ItIsLeakedRatherThanFreedUnderTheGpu), 1),
            "a resource whose submission is still held was not leaked and counted"
        );
        assert_eq!(
            (once_run, leaked_once_run),
            (Ok(()), 1),
            "a resource whose submission ran was not let go of"
        );
    }
}
