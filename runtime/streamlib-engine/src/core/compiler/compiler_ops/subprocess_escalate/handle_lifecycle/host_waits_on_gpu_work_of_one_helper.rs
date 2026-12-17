// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long the engine's threads blocked on the GPU's work for one helper,
//! which the next of its frame program's ticks to run carries.

use std::sync::atomic::{AtomicU64, Ordering};

use super::super::pass_lists::nanoseconds_of;
use super::EscalateHandleRegistry;
use crate::vulkan::rhi::this_threads_host_waits_on_gpu_work;

/// The nanoseconds waited for one helper that no tick carried yet.
#[derive(Default)]
pub(super) struct HostWaitsOnGpuWorkOfOneHelper {
    no_tick_carried_yet_ns: AtomicU64,
}

impl EscalateHandleRegistry {
    /// Run `handling`, which handles something for this helper on this
    /// thread, counting how long it blocks on the GPU's work as the helper's.
    pub(crate) fn counting_its_host_waits_on_gpu_work<Handled>(
        &self,
        handling: impl FnOnce() -> Handled,
    ) -> Handled {
        let waited_before = this_threads_host_waits_on_gpu_work();
        let handled = handling();
        let waited = this_threads_host_waits_on_gpu_work() - waited_before;
        self.host_waits_on_gpu_work
            .no_tick_carried_yet_ns
            .fetch_add(nanoseconds_of(waited), Ordering::Relaxed);
        handled
    }

    /// How long the engine's threads blocked on the GPU's work for this
    /// helper since this was last called, in nanoseconds.
    pub(crate) fn take_its_host_waits_on_gpu_work_ns(&self) -> u64 {
        self.host_waits_on_gpu_work
            .no_tick_carried_yet_ns
            .swap(0, Ordering::Relaxed)
    }
}
