// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch a test holds back on the GPU behind a host timeline, let go however the test ends.

use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore};

/// Lets the GPU run the batch held back behind `timeline`, and when dropped
/// before anything has, lets it go and waits for the device to drain: a test
/// that fails never leaves the GPU waiting, or writing into what the test
/// frees. A test that let the GPU go has joined the work it held already, and
/// drains nothing: other tests in its process share the device, and a drain
/// holds every queue until their held work runs too.
pub(super) struct GpuLetGoOnDrop<'test> {
    pub(super) host_device: &'test HostVulkanDevice,
    pub(super) timeline: &'test HostVulkanTimelineSemaphore,
    pub(super) let_go: bool,
}

impl GpuLetGoOnDrop<'_> {
    pub(super) fn let_go(&mut self) {
        if !self.let_go {
            self.let_go = true;
            self.timeline.signal_host(1).expect("the GPU is let go");
        }
    }

    /// Wait for the device to drain, for a test whose held work may still run
    /// after it was let go: one whose batch returned before the GPU ran it.
    pub(super) fn drain(&self) {
        let _ = self.host_device.wait_idle();
    }
}

impl Drop for GpuLetGoOnDrop<'_> {
    fn drop(&mut self) {
        if !self.let_go {
            self.let_go = true;
            let _ = self.timeline.signal_host(1);
            let _ = self.host_device.wait_idle();
        }
    }
}

/// How long a test waits for a write it holds back on the GPU to be submitted
/// and record the value it signals.
const A_HELD_BACK_WRITE_IS_SUBMITTED_WITHIN: std::time::Duration =
    std::time::Duration::from_secs(5);

/// The bound on a wait for a value the GPU reaches once it is let go.
const A_LET_GO_WRITE_LANDS_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

/// Run `write` — submissions writing the texture registered under
/// `surface_id` outside a pass list, answered once they have completed — on
/// another thread while the GPU is held back from running the first, and
/// check that it signals the texture's completion timeline in its own
/// submission: the value it records as the texture's latest write, past any
/// recorded before, is not reached while the GPU is held back and the write
/// has not answered, and is reached once the GPU is let go. Answers what
/// `write` answered, and the latest write it recorded, which the timeline has
/// reached: the held-back one's value, or a later write's after it.
pub(super) fn a_write_outside_a_pass_list_held_back_on_the_gpu<Answer: Send>(
    gpu: &crate::core::context::GpuContext,
    surface_id: &str,
    write: impl FnOnce() -> Answer + Send,
) -> (Answer, u64) {
    let host_device = std::sync::Arc::clone(&gpu.device().inner);
    let completion_timeline = std::sync::Arc::clone(
        gpu.producer_registered_texture_for_surface_id(surface_id)
            .expect("the written texture is registered")
            .completion_timeline()
            .expect("the written texture carries a completion timeline"),
    );
    let gate = std::sync::Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    let latest_write_before = completion_timeline.latest_submitted_write();
    gpu.hold_the_next_write_outside_a_pass_list_back_until(std::sync::Arc::clone(&gate), 1);
    std::thread::scope(|scope| {
        // Let go however this ends, before the scope joins the write's thread.
        let mut gpu_held_back = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        let writing = scope.spawn(write);
        let deadline = std::time::Instant::now() + A_HELD_BACK_WRITE_IS_SUBMITTED_WITHIN;
        let value_signaled = loop {
            if let Some(value) = completion_timeline.latest_submitted_write()
                && Some(value) != latest_write_before
            {
                break value;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the write held back on the GPU recorded no value on the texture's completion \
                 timeline, so it signals none"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert!(
            completion_timeline
                .timeline()
                .current_value()
                .expect("the timeline reads")
                < value_signaled,
            "the texture's completion timeline reached the write's value while the GPU was held \
             back from running it"
        );
        assert!(
            !writing.is_finished(),
            "the write answered while the GPU was held back from running it"
        );
        gpu_held_back.let_go();
        let answer = writing.join().expect("the write's thread");
        let latest_write = completion_timeline
            .latest_submitted_write()
            .expect("the held-back write stays recorded");
        completion_timeline
            .timeline()
            .wait(latest_write, A_LET_GO_WRITE_LANDS_WITHIN.as_nanos() as u64)
            .expect("let go, the write signals the texture's completion timeline");
        (answer, latest_write)
    })
}
