// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A kernel or acceleration structure this context lets go of, kept until the
//! GPU work that used it has completed, so a release never waits on the GPU.

use super::*;

use crate::core::rhi::GpuQueueSubmissionsSnapshot;
use crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot;

impl GpuContext {
    /// Let go of `released`, a kernel or acceleration structure this context
    /// released, once `submissions_using_it` — every submission that used it
    /// — have completed: at once where they already have, and otherwise among
    /// the holds of batches of passes, let go of as theirs are. Either way its
    /// drop finds nothing left to wait for.
    pub(super) fn let_go_once_the_submissions_using_it_complete(
        &self,
        submissions_using_it: HostVulkanQueueSubmissionsSnapshot,
        released: Box<dyn Send>,
    ) {
        let already_completed = self
            .device
            .inner
            .every_queue_submission_in_snapshot_has_completed(&submissions_using_it)
            .unwrap_or(false);
        if already_completed {
            drop(released);
            return;
        }
        self.hold_until_the_submission_completes(
            GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(submissions_using_it),
            released,
        );
    }
}
