// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long each thread of this process blocked on the GPU's work: each of
//! this crate's waits on a fence, a timeline or a device, timed where it calls
//! Vulkan, so a wait moved from one place to another is still counted. A
//! thread blocked on a lock another holds through such a wait is not timed.

use std::cell::Cell;
use std::time::{Duration, Instant};

use vulkanalia::VkResult;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

thread_local! {
    static THIS_THREADS_HOST_WAITS_ON_GPU_WORK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// How long this thread has blocked on the GPU's work since it began: a span's
/// waits are what [`timing_this_threads_host_waits_on_gpu_work`] answers. A time, where
/// `HostVulkanDevice::counted_host_waits_on_gpu_work_count` is the number of
/// the stalls made through its counted seams.
fn this_threads_host_waits_on_gpu_work() -> Duration {
    THIS_THREADS_HOST_WAITS_ON_GPU_WORK.get()
}

/// Do `work` on this thread, answering its outcome and how long this thread
/// blocked on the GPU's work in it.
pub(crate) fn timing_this_threads_host_waits_on_gpu_work<Outcome>(
    work: impl FnOnce() -> Outcome,
) -> (Outcome, Duration) {
    let waited_before = this_threads_host_waits_on_gpu_work();
    let outcome = work();
    (
        outcome,
        this_threads_host_waits_on_gpu_work() - waited_before,
    )
}

/// Make `wait`, which blocks this thread on the GPU's work, timed into
/// [`this_threads_host_waits_on_gpu_work`].
pub(crate) fn timed_as_a_host_wait<Outcome>(wait: impl FnOnce() -> Outcome) -> Outcome {
    let waiting_since = Instant::now();
    let outcome = wait();
    let waited = waiting_since.elapsed();
    THIS_THREADS_HOST_WAITS_ON_GPU_WORK.set(THIS_THREADS_HOST_WAITS_ON_GPU_WORK.get() + waited);
    outcome
}

/// The Vulkan waits on a fence or a timeline, each timed into
/// [`this_threads_host_waits_on_gpu_work`].
pub(crate) trait HostWaitsOnGpuWorkTimed {
    /// `vkWaitForFences`, waiting for every one of `fences`.
    ///
    /// # Safety
    /// As `vkWaitForFences`.
    unsafe fn wait_for_every_fence_timed(
        &self,
        fences: &[vk::Fence],
        timeout_ns: u64,
    ) -> VkResult<vk::SuccessCode>;

    /// `vkWaitSemaphores`.
    ///
    /// # Safety
    /// As `vkWaitSemaphores`.
    unsafe fn wait_semaphores_timed(
        &self,
        wait_info: &vk::SemaphoreWaitInfo,
        timeout_ns: u64,
    ) -> VkResult<vk::SuccessCode>;
}

impl HostWaitsOnGpuWorkTimed for vulkanalia::Device {
    unsafe fn wait_for_every_fence_timed(
        &self,
        fences: &[vk::Fence],
        timeout_ns: u64,
    ) -> VkResult<vk::SuccessCode> {
        timed_as_a_host_wait(|| unsafe { self.wait_for_fences(fences, true, timeout_ns) })
    }

    unsafe fn wait_semaphores_timed(
        &self,
        wait_info: &vk::SemaphoreWaitInfo,
        timeout_ns: u64,
    ) -> VkResult<vk::SuccessCode> {
        timed_as_a_host_wait(|| unsafe { self.wait_semaphores(wait_info, timeout_ns) })
    }
}
