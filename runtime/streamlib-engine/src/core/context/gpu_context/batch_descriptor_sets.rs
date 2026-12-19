// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which submission last recorded through each descriptor set a batch of compute dispatches or
//! graphics draws records through, so a batch records through a set only once the GPU is done
//! with it: a set, and what is staged on it, is rewritten for the next recording through it.
//! Every wait a batch makes on a submission is bounded, here.

use std::collections::HashMap;

use super::GpuContext;
use crate::core::rhi::GpuQueueSubmissionsSnapshot;
use crate::core::{Error, Result};
use crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot;

/// The longest any wait on a batch's submission lasts: a batch's wait for a
/// free descriptor set, a graphics batch's own wait, a geometry refill waiting
/// for the draws reading it, and holds let go of with a context. A submission
/// running longer is taken for a hung GPU, and the wait is refused by name.
/// The span a reader on another device waits for a producer's write.
pub(crate) const LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION: std::time::Duration =
    streamlib_consumer_rhi::LONGEST_A_READ_WAITS_FOR_ITS_PRODUCERS_WRITE;

/// The latest queue submission that recorded through each descriptor set of each kernel a
/// batch records through, keyed by the kernel's handle and the set's index.
pub(super) type LatestSubmissionPerBatchDescriptorSet =
    HashMap<(usize, usize), HostVulkanQueueSubmissionsSnapshot>;

/// The lock over a [`LatestSubmissionPerBatchDescriptorSet`], held while a batch records and
/// submits through the sets it picked.
pub(super) type LockedLatestSubmissions<'lock> =
    parking_lot::MutexGuard<'lock, LatestSubmissionPerBatchDescriptorSet>;

/// What looking over some of a kernel's descriptor sets found.
pub(super) enum DescriptorSetsLookedOver {
    /// The first set looked at that no running submission records through.
    Free(usize),
    /// Every set looked at is in use: the running submission that completes
    /// first.
    EveryOneRunning(HostVulkanQueueSubmissionsSnapshot),
    /// No set was looked at.
    NoneLookedAt,
}

impl GpuContext {
    /// The submission that last recorded through `descriptor_set`, while it still runs.
    pub(super) fn running_submission_through(
        &self,
        latest_submissions: &LatestSubmissionPerBatchDescriptorSet,
        descriptor_set: (usize, usize),
    ) -> Result<Option<HostVulkanQueueSubmissionsSnapshot>> {
        match latest_submissions.get(&descriptor_set) {
            Some(latest)
                if !self
                    .device
                    .inner
                    .every_queue_submission_in_snapshot_has_completed(latest)? =>
            {
                Ok(Some(*latest))
            }
            _ => Ok(None),
        }
    }

    /// The first of `kernel_key`'s `descriptor_sets` no running submission records through, or,
    /// with every one running, the running submission that completes first.
    pub(super) fn first_free_descriptor_set(
        &self,
        latest_submissions: &LatestSubmissionPerBatchDescriptorSet,
        kernel_key: usize,
        descriptor_sets: impl IntoIterator<Item = usize>,
    ) -> Result<DescriptorSetsLookedOver> {
        let mut looked_over = DescriptorSetsLookedOver::NoneLookedAt;
        for set in descriptor_sets {
            match self.running_submission_through(latest_submissions, (kernel_key, set))? {
                Some(running) => {
                    looked_over = DescriptorSetsLookedOver::EveryOneRunning(match looked_over {
                        DescriptorSetsLookedOver::EveryOneRunning(running_before) => {
                            running_before.the_one_completing_first(&running)
                        }
                        _ => running,
                    })
                }
                None => return Ok(DescriptorSetsLookedOver::Free(set)),
            }
        }
        Ok(looked_over)
    }

    /// The longest a wait on a batch's submission lasts:
    /// [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`], or the bound a test set.
    pub(crate) fn longest_a_wait_on_a_batchs_submission(&self) -> std::time::Duration {
        #[cfg(all(test, target_os = "linux"))]
        if let Some(longest_wait) = *self.longest_a_wait_on_a_batchs_submission_a_test_set.lock() {
            return longest_wait;
        }
        LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION
    }

    /// Have every later wait on a batch's submission last at most
    /// `longest_wait`, or [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`] again for
    /// `None`.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn wait_on_a_batchs_submission_at_most(
        &self,
        longest_wait: Option<std::time::Duration>,
    ) {
        *self.longest_a_wait_on_a_batchs_submission_a_test_set.lock() = longest_wait;
    }

    /// Block until every queue submission `submission` names has completed,
    /// counted as a stall, or until [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`]
    /// after `waiting_since`, when the caller began waiting: a wait that
    /// reaches it is refused naming `what_waited`.
    pub(crate) fn wait_for_a_batchs_submission_before(
        &self,
        submission: &GpuQueueSubmissionsSnapshot,
        what_waited: &str,
        waiting_since: std::time::Instant,
    ) -> Result<()> {
        let longest_wait = self.longest_a_wait_on_a_batchs_submission();
        let left =
            (waiting_since + longest_wait).saturating_duration_since(std::time::Instant::now());
        let completed = !left.is_zero()
            && self
                .device
                .inner
                .wait_for_queue_submissions_blocking_counted_at_most(
                    submission.vulkan_queue_submissions(),
                    left,
                    format_args!("{what_waited}"),
                )?;
        if completed {
            return Ok(());
        }
        Err(Error::GpuError(format!(
            "{what_waited} waited {longest_wait:?} for GPU work it \
             depends on, which had not completed by then; the GPU is taken for hung"
        )))
    }

    /// Lock `latest_submissions` once `pick` finds the sets a batch records through free,
    /// handing back what it picked. When `pick` names a running submission instead, wait for
    /// it with the lock let go, counted as `waiting_for`, and pick again; every wait together
    /// lasts at most [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`].
    pub(super) fn lock_once_the_batchs_descriptor_sets_are_free<'lock, Picked>(
        &self,
        latest_submissions: &'lock parking_lot::Mutex<LatestSubmissionPerBatchDescriptorSet>,
        waiting_for: &str,
        mut pick: impl FnMut(
            &LatestSubmissionPerBatchDescriptorSet,
        )
            -> Result<std::result::Result<Picked, HostVulkanQueueSubmissionsSnapshot>>,
    ) -> Result<(LockedLatestSubmissions<'lock>, Picked)> {
        let waiting_since = std::time::Instant::now();
        loop {
            let locked = latest_submissions.lock();
            match pick(&locked)? {
                Ok(picked) => return Ok((locked, picked)),
                Err(running) => {
                    drop(locked);
                    self.wait_for_a_batchs_submission_before(
                        &GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(running),
                        waiting_for,
                        waiting_since,
                    )?;
                }
            }
        }
    }
}
