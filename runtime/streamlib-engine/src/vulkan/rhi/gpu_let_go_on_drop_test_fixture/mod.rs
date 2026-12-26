// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! GPU work a test holds back behind a host timeline, let go once however the
//! test ends.

use std::time::Instant;

use parking_lot::Mutex;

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
    /// When the work began to be let go; `None` until it is. Held while the
    /// work is let go, so no caller returns before it is set.
    let_go_at: Mutex<Option<Instant>>,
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
            let_go_at: Mutex::new(None),
        }
    }

    /// Let the held-back work run, unless it was let go already.
    pub(crate) fn let_go(&self) {
        if let Some(signaled) = self.let_go_unless_let_go_already() {
            signaled.expect("the GPU is let go");
        }
    }

    /// Note when the work is let go and let it go, once, answering how its
    /// signal went; `None` where it was let go already. A caller racing
    /// another returns only once the other has noted when.
    fn let_go_unless_let_go_already(&self) -> Option<crate::core::Result<()>> {
        let mut let_go_at = self.let_go_at.lock();
        if let_go_at.is_some() {
            return None;
        }
        *let_go_at = Some(Instant::now());
        Some(self.timeline.signal_host(1))
    }

    /// When the held-back work began to be let go, read before the GPU could
    /// run it; `None` until it is.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn let_go_at(&self) -> Option<Instant> {
        *self.let_go_at.lock()
    }

    /// Wait for the device to drain, for a test whose held work may still run
    /// after it was let go: one whose batch returned before the GPU ran it.
    pub(crate) fn drain(&self) {
        let _ = self.host_device.wait_idle();
    }
}

impl Drop for GpuLetGoOnDrop<'_> {
    fn drop(&mut self) {
        if self.let_go_unless_let_go_already().is_some() {
            let _ = self.host_device.wait_idle();
        }
    }
}

/// Lets every one of several held-back works go when dropped, then drains the
/// device once where it let any go, as each one's own drop would: dropped
/// first, a panic included, it keeps one's drain from waiting on work only a
/// later one lets go, and the test still ends only once that work has run.
#[cfg(target_os = "linux")]
pub(crate) struct GpuLetGoOfEveryOneOnDrop<'held, 'test>(
    pub(crate) &'held [&'held GpuLetGoOnDrop<'test>],
);

#[cfg(target_os = "linux")]
impl Drop for GpuLetGoOfEveryOneOnDrop<'_, '_> {
    fn drop(&mut self) {
        let mut let_any_go = false;
        for held_back in self.0 {
            let_any_go |= held_back.let_go_unless_let_go_already().is_some();
        }
        if let (true, Some(held_back)) = (let_any_go, self.0.first()) {
            let _ = held_back.host_device.wait_idle();
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
