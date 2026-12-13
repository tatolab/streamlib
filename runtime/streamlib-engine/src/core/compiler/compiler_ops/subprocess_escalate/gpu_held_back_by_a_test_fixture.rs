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
