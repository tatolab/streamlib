// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The semaphore infos of one queue submission waiting on and signaling
//! timelines.

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use super::vulkan_sync::HostVulkanTimelineSemaphore;

/// The wait infos for `wait` (`(timeline, value)`), where there is one, and
/// the signal infos for each `(timeline, value)` of `signals`, each at every
/// command's stage, for one `vk::SubmitInfo2`.
pub(crate) fn timeline_wait_and_signal_submit_infos(
    wait: Option<(&HostVulkanTimelineSemaphore, u64)>,
    signals: &[(&HostVulkanTimelineSemaphore, u64)],
) -> (Vec<vk::SemaphoreSubmitInfo>, Vec<vk::SemaphoreSubmitInfo>) {
    let semaphore_submit_info = |(timeline, value): (&HostVulkanTimelineSemaphore, u64)| {
        vk::SemaphoreSubmitInfo::builder()
            .semaphore(timeline.semaphore())
            .value(value)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .build()
    };
    (
        wait.into_iter().map(semaphore_submit_info).collect(),
        signals.iter().copied().map(semaphore_submit_info).collect(),
    )
}
