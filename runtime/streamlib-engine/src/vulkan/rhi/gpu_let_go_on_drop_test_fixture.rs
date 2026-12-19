// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! GPU work a test holds back behind a host timeline, let go once however the
//! test ends.

#![cfg(all(test, target_os = "linux"))]

use std::sync::atomic::{AtomicBool, Ordering};

use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore};

/// Lets the GPU run the work held back behind `timeline`, once, from whichever
/// thread gets there first, and when dropped before anything has, lets it go
/// and waits for the device to drain: a test that fails never leaves the GPU
/// waiting, or writing into what the test frees. A test that let the GPU go
/// has joined the work it held already, and drains nothing: other tests in its
/// process share the device, and a drain holds every queue until their held
/// work runs too.
pub(crate) struct GpuLetGoOnDrop<'test> {
    host_device: &'test HostVulkanDevice,
    timeline: &'test HostVulkanTimelineSemaphore,
    let_go: AtomicBool,
}

impl<'test> GpuLetGoOnDrop<'test> {
    /// The work on `host_device` held back until `timeline` reaches 1.
    pub(crate) fn holding_back(
        host_device: &'test HostVulkanDevice,
        timeline: &'test HostVulkanTimelineSemaphore,
    ) -> Self {
        Self {
            host_device,
            timeline,
            let_go: AtomicBool::new(false),
        }
    }

    /// Let the held-back work run, unless it was let go already.
    pub(crate) fn let_go(&self) {
        if !self.let_go.swap(true, Ordering::AcqRel) {
            self.timeline.signal_host(1).expect("the GPU is let go");
        }
    }

    /// Whether the held-back work was let go.
    pub(crate) fn was_let_go(&self) -> bool {
        self.let_go.load(Ordering::Acquire)
    }

    /// Wait for the device to drain, for a test whose held work may still run
    /// after it was let go: one whose batch returned before the GPU ran it.
    pub(crate) fn drain(&self) {
        let _ = self.host_device.wait_idle();
    }
}

impl Drop for GpuLetGoOnDrop<'_> {
    fn drop(&mut self) {
        if !self.let_go.swap(true, Ordering::AcqRel) {
            let _ = self.timeline.signal_host(1);
            let _ = self.host_device.wait_idle();
        }
    }
}
