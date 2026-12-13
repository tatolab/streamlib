// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which submission last recorded through each descriptor set a batch of compute dispatches or
//! graphics draws records through, so a batch records through a set only once the GPU is done
//! with it: a set, and what is staged on it, is rewritten for the next recording through it.

use std::collections::HashMap;

use super::GpuContext;
use crate::core::Result;
use crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot;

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
    /// Every set looked at is in use: the running submission of the last one.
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

    /// The first of `kernel_key`'s `descriptor_sets` no running submission records through.
    pub(super) fn first_free_descriptor_set(
        &self,
        latest_submissions: &LatestSubmissionPerBatchDescriptorSet,
        kernel_key: usize,
        descriptor_sets: impl IntoIterator<Item = usize>,
    ) -> Result<DescriptorSetsLookedOver> {
        let mut looked_over = DescriptorSetsLookedOver::NoneLookedAt;
        for set in descriptor_sets {
            match self.running_submission_through(latest_submissions, (kernel_key, set))? {
                Some(running) => looked_over = DescriptorSetsLookedOver::EveryOneRunning(running),
                None => return Ok(DescriptorSetsLookedOver::Free(set)),
            }
        }
        Ok(looked_over)
    }

    /// Lock `latest_submissions` once `pick` finds the sets a batch records through free,
    /// handing back what it picked. When `pick` names a running submission instead, wait for
    /// it with the lock let go, counted as `waiting_for`, and pick again.
    pub(super) fn lock_once_the_batchs_descriptor_sets_are_free<'lock, Picked>(
        &self,
        latest_submissions: &'lock parking_lot::Mutex<LatestSubmissionPerBatchDescriptorSet>,
        waiting_for: &str,
        mut pick: impl FnMut(
            &LatestSubmissionPerBatchDescriptorSet,
        )
            -> Result<std::result::Result<Picked, HostVulkanQueueSubmissionsSnapshot>>,
    ) -> Result<(LockedLatestSubmissions<'lock>, Picked)> {
        loop {
            let locked = latest_submissions.lock();
            match pick(&locked)? {
                Ok(picked) => return Ok((locked, picked)),
                Err(running) => {
                    drop(locked);
                    self.device
                        .inner
                        .wait_for_queue_submissions_blocking_counted(
                            &running,
                            format_args!("{waiting_for}"),
                        )?;
                }
            }
        }
    }
}
