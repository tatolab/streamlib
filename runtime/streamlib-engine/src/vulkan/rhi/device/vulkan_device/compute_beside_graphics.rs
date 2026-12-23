// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The compute queue running beside the graphics queue: the resources both
//! use, and what a submission to one waits for on the other.
//!
//! A submission to any other queue waits for every submission the compute
//! queue was handed before it, so it needs to know of none of them. One pass
//! list on the compute queue waits for less: the submissions that used what it
//! uses, and the latest that was no pass list, which noted itself on nothing.

use std::sync::atomic::Ordering;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use super::HostVulkanDevice;
use crate::core::Result;
use crate::vulkan::rhi::command_recording_and_sync::vulkan_queue_submission_completion::{
    HostVulkanQueueSubmissionCompletionTimelines, HostVulkanQueueSubmissionsSnapshot,
    HostVulkanSubmissionQueue,
};

/// What a submission says of the resources it uses.
#[derive(Clone, Copy)]
pub(crate) enum WhatASubmissionUses<'submission> {
    /// Nothing: every pass list on the compute queue waits for it.
    Unsaid,
    /// It is made of pass lists alone, each noted on every resource it uses
    /// that a pass list on the compute queue may use, once the queue has it.
    /// Handed to the compute queue, it runs once the submissions named here
    /// have completed.
    NotedOnEachResource {
        used_before_by: &'submission HostVulkanQueueSubmissionsSnapshot,
    },
}

impl HostVulkanDevice {
    /// Whether the compute queue runs beside the graphics queue, so the
    /// resources both use are shared between their families.
    pub(crate) fn queues_share_the_resources_both_use(&self) -> bool {
        !self.queue_families_sharing_a_resource.is_empty()
    }

    /// The families a resource both queues use is shared between; none where
    /// there is no compute queue beside the graphics one.
    pub(crate) fn queue_families_sharing_a_resource(&self) -> &[u32] {
        &self.queue_families_sharing_a_resource
    }

    /// The sharing mode of a resource both queues use.
    pub(crate) fn sharing_mode_of_a_resource_both_queues_use(&self) -> vk::SharingMode {
        if self.queues_share_the_resources_both_use() {
            vk::SharingMode::CONCURRENT
        } else {
            vk::SharingMode::EXCLUSIVE
        }
    }

    /// Note `image`, just made for both queues to use, and answer whether it
    /// is shared between their families.
    pub(crate) fn note_an_image_both_queues_use(&self, image: vk::Image) -> bool {
        let shared = self.queues_share_the_resources_both_use();
        if shared {
            self.images_shared_between_queue_families
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(image.as_raw());
        }
        shared
    }

    /// Forget `image`, about to be destroyed: another may take its handle.
    pub(crate) fn forget_an_image_shared_between_queue_families(&self, image: vk::Image) {
        self.images_shared_between_queue_families
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&image.as_raw());
    }

    /// The family a barrier handing `image` to another process, or taking it
    /// back, names as the engine's own: none for an image shared between
    /// families, which no family owns.
    pub(crate) fn queue_family_owning(&self, image: vk::Image) -> u32 {
        let shared = self
            .images_shared_between_queue_families
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(&image.as_raw());
        if shared {
            vk::QUEUE_FAMILY_IGNORED
        } else {
            self.queue_family_index
        }
    }

    /// What a submission to `queue` that uses `what_it_uses` waits for on the
    /// other queues before it runs. Called while no
    /// other submission is made to any queue.
    pub(super) fn waits_on_the_other_queues(
        &self,
        completion_timelines: &HostVulkanQueueSubmissionCompletionTimelines,
        queue: HostVulkanSubmissionQueue,
        what_it_uses: WhatASubmissionUses<'_>,
    ) -> Result<WaitsOnTheOtherQueues> {
        if self.compute_queue.is_none() {
            return Ok(WaitsOnTheOtherQueues::default());
        }
        let so_far = completion_timelines.snapshot_of_submissions_made_so_far();
        if queue == HostVulkanSubmissionQueue::Compute {
            let waited_for = match what_it_uses {
                WhatASubmissionUses::Unsaid => so_far,
                WhatASubmissionUses::NotedOnEachResource { used_before_by } => used_before_by
                    .covering_both(
                        &self
                            .submissions_every_compute_pass_list_waits_for
                            .every_submission_using_it(),
                    ),
            };
            return Ok(WaitsOnTheOtherQueues {
                waits: completion_timelines
                    .waits_for_the_other_queues_submissions(queue, &waited_for)?,
                compute_submission_waited_for: None,
            });
        }
        let on_the_compute_queue =
            so_far.latest_submitted_value_on(HostVulkanSubmissionQueue::Compute);
        // A wait holds back everything the queue is handed after it too, so
        // each submission of the compute queue is waited for once.
        if on_the_compute_queue
            <= self.compute_submission_waited_for_on_each_queue[queue.index()]
                .load(Ordering::Acquire)
        {
            return Ok(WaitsOnTheOtherQueues::default());
        }
        Ok(WaitsOnTheOtherQueues {
            waits: completion_timelines.waits_for_the_other_queues_submissions(
                queue,
                &so_far.on_the_compute_queue_alone(),
            )?,
            compute_submission_waited_for: Some(on_the_compute_queue),
        })
    }

    /// Note `submission`, which `queue` took with `waited`, as what later
    /// submissions to the other queues wait for. Called while no
    /// other submission is made to any queue.
    pub(super) fn note_what_the_other_queues_wait_for(
        &self,
        queue: HostVulkanSubmissionQueue,
        waited: &WaitsOnTheOtherQueues,
        what_it_uses: WhatASubmissionUses<'_>,
        submission: &HostVulkanQueueSubmissionsSnapshot,
    ) {
        if let Some(waited_for) = waited.compute_submission_waited_for {
            self.compute_submission_waited_for_on_each_queue[queue.index()]
                .store(waited_for, Ordering::Release);
        }
        if matches!(what_it_uses, WhatASubmissionUses::Unsaid) {
            self.submissions_every_compute_pass_list_waits_for
                .note_a_submission_using_it(submission);
        }
    }
}

/// What a submission waits for on the queues it was not handed to.
#[derive(Default)]
pub(super) struct WaitsOnTheOtherQueues {
    waits: Vec<vk::SemaphoreSubmitInfo>,
    /// The compute queue's latest submission as the waits were taken, where
    /// they cover it.
    compute_submission_waited_for: Option<u64>,
}

impl WaitsOnTheOtherQueues {
    /// Every wait of `first`, the first batch of the submission, and these.
    /// A batch after it runs later in submission order, which a wait of the
    /// first covers too. `None` where there is nothing to add.
    ///
    /// # Safety
    /// `first` is valid for `vkQueueSubmit2`.
    pub(super) unsafe fn with_those_of(
        &self,
        first: &vk::SubmitInfo2,
    ) -> Option<Vec<vk::SemaphoreSubmitInfo>> {
        if self.waits.is_empty() {
            return None;
        }
        let its_own: &[vk::SemaphoreSubmitInfo] = if first.wait_semaphore_info_count == 0 {
            &[]
        } else {
            // SAFETY: a valid submit info points at that many live infos.
            unsafe {
                std::slice::from_raw_parts(
                    first.wait_semaphore_infos,
                    first.wait_semaphore_info_count as usize,
                )
            }
        };
        Some(its_own.iter().chain(&self.waits).copied().collect())
    }
}
