// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long the engine's threads blocked on the GPU's work for one helper,
//! which the next of its frame program's ticks to run carries.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::super::pass_lists::nanoseconds_of;
use super::EscalateHandleRegistry;
use crate::vulkan::rhi::this_threads_host_waits_on_gpu_work;

/// The nanoseconds waited for one helper that no tick carried yet.
#[derive(Default)]
pub(super) struct HostWaitsOnGpuWorkOfOneHelper {
    no_tick_carried_yet_ns: AtomicU64,
}

/// Counts how long this thread blocks on the GPU's work as one helper's, from
/// where it is made until it is dropped.
pub(crate) struct ThisThreadsHostWaitsCountedForAHelper<'helper> {
    counted_for: &'helper HostWaitsOnGpuWorkOfOneHelper,
    /// This thread's waits up to the latest counted.
    counted_up_to: Cell<Duration>,
}

impl ThisThreadsHostWaitsCountedForAHelper<'_> {
    /// Count the waits so far, for a tick answered before its thread is done
    /// with it.
    pub(crate) fn count_those_so_far(&self) {
        let so_far = this_threads_host_waits_on_gpu_work();
        let not_counted_yet = so_far - self.counted_up_to.replace(so_far);
        self.counted_for
            .no_tick_carried_yet_ns
            .fetch_add(nanoseconds_of(not_counted_yet), Ordering::Relaxed);
    }
}

impl Drop for ThisThreadsHostWaitsCountedForAHelper<'_> {
    fn drop(&mut self) {
        self.count_those_so_far();
    }
}

impl EscalateHandleRegistry {
    /// Count this thread's waits on the GPU's work as this helper's from here
    /// until the answer is dropped.
    pub(crate) fn counting_this_threads_host_waits_on_gpu_work(
        &self,
    ) -> ThisThreadsHostWaitsCountedForAHelper<'_> {
        ThisThreadsHostWaitsCountedForAHelper {
            counted_for: &self.host_waits_on_gpu_work,
            counted_up_to: Cell::new(this_threads_host_waits_on_gpu_work()),
        }
    }

    /// Run `handling`, which handles something for this helper on this
    /// thread, counting how long it blocks on the GPU's work as the helper's.
    pub(crate) fn counting_its_host_waits_on_gpu_work<Handled>(
        &self,
        handling: impl FnOnce() -> Handled,
    ) -> Handled {
        let _counting = self.counting_this_threads_host_waits_on_gpu_work();
        handling()
    }

    /// How long the engine's threads blocked on the GPU's work for this
    /// helper since this was last called, in nanoseconds.
    pub(crate) fn take_its_host_waits_on_gpu_work_ns(&self) -> u64 {
        self.host_waits_on_gpu_work
            .no_tick_carried_yet_ns
            .swap(0, Ordering::Relaxed)
    }
}
