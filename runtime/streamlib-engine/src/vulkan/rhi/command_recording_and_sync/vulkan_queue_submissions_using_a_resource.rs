// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The queue submissions that used one GPU resource: a kernel whose pipeline
//! and descriptor sets they recorded, or an acceleration structure a trace
//! they submitted reads. A resource is destroyed once those submissions alone
//! have completed, so letting one go never waits for the rest of the device's
//! work, nor holds a queue's submission lock while it waits.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;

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
    /// How many were leaked rather than freed under the GPU.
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
        self.leaked_count.load(Ordering::SeqCst)
    }

    /// Have every later destruction wait at most `longest_wait` for its
    /// submissions, or the engine's own bound again for `None`.
    #[cfg(test)]
    pub(crate) fn wait_at_most(&self, longest_wait: Option<Duration>) {
        *self.longest_wait_a_test_set.lock() = longest_wait;
    }
}

/// The latest submission on each engine queue that used one resource.
#[derive(Debug, Default)]
pub(crate) struct HostVulkanQueueSubmissionsUsingAResource {
    covering_every_one: Mutex<HostVulkanQueueSubmissionsSnapshot>,
}

/// Whether a resource may be destroyed, once its submissions were waited for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhetherAResourceMayBeDestroyed {
    /// Every submission that used it has completed.
    EverySubmissionUsingItCompleted,
    /// A submission that used it had not completed within the wait, or its
    /// completion could not be read: the resource is leaked rather than freed
    /// under the GPU.
    ItIsLeakedRatherThanFreedUnderTheGpu,
}

impl HostVulkanQueueSubmissionsUsingAResource {
    /// Note `submission` as one that used the resource.
    pub(crate) fn note_a_submission_using_it(
        &self,
        submission: &HostVulkanQueueSubmissionsSnapshot,
    ) {
        let mut covering_every_one = self.covering_every_one.lock();
        *covering_every_one = covering_every_one.covering_both(submission);
    }

    /// The latest submission on each queue that used the resource so far.
    pub(crate) fn every_submission_using_it(&self) -> HostVulkanQueueSubmissionsSnapshot {
        *self.covering_every_one.lock()
    }

    /// Block until every submission that used the resource has completed, on
    /// the queues' completion timelines alone: no queue's submission lock is
    /// taken, so every other submission goes on meanwhile. Waits at most
    /// [`LONGEST_A_RESOURCE_WAITS_FOR_ITS_SUBMISSIONS_WHEN_DESTROYED`]; past it,
    /// or where completion cannot be read, the resource is counted leaked on
    /// `device` and logged, naming it `what_is_destroyed`.
    pub(crate) fn wait_before_it_is_destroyed(
        &self,
        device: &HostVulkanDevice,
        what_is_destroyed: std::fmt::Arguments<'_>,
    ) -> WhetherAResourceMayBeDestroyed {
        let destroyed = &device.resources_destroyed_once_their_submissions_complete;
        let longest_wait = destroyed.longest_wait();
        let submissions = self.every_submission_using_it();
        let why_it_is_leaked = match device
            .wait_for_every_queue_submission_in_snapshot(&submissions, longest_wait)
        {
            Ok(true) => return WhetherAResourceMayBeDestroyed::EverySubmissionUsingItCompleted,
            Ok(false) => format!("GPU work using it did not complete within {longest_wait:?}"),
            Err(unreadable) => {
                format!("whether the GPU work using it completed could not be read: {unreadable}")
            }
        };
        destroyed.leaked_count.fetch_add(1, Ordering::SeqCst);
        tracing::error!(
            "{what_is_destroyed} was let go of, and {why_it_is_leaked}; it is leaked rather than \
             freed under the GPU"
        );
        WhetherAResourceMayBeDestroyed::ItIsLeakedRatherThanFreedUnderTheGpu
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
        destroyed.wait_at_most(Some(Duration::from_millis(50)));
        let leaked_before = destroyed.leaked_count();

        let while_held = used.wait_before_it_is_destroyed(&device, format_args!("a resource"));
        let leaked_while_held = destroyed.leaked_count() - leaked_before;
        gate.signal_host(1).expect("the submission is let go");
        destroyed.wait_at_most(Some(Duration::from_secs(10)));
        let once_run = used.wait_before_it_is_destroyed(&device, format_args!("a resource"));
        let leaked_once_run = destroyed.leaked_count() - leaked_before;
        destroyed.wait_at_most(None);
        recorder
            .wait_for_completion()
            .expect("the submission completes");

        assert_eq!(
            (while_held, leaked_while_held),
            (
                WhetherAResourceMayBeDestroyed::ItIsLeakedRatherThanFreedUnderTheGpu,
                1
            ),
            "a resource whose submission is still held was not leaked and counted"
        );
        assert_eq!(
            (once_run, leaked_once_run),
            (
                WhetherAResourceMayBeDestroyed::EverySubmissionUsingItCompleted,
                1
            ),
            "a resource whose submission ran was not let go of"
        );
    }
}
