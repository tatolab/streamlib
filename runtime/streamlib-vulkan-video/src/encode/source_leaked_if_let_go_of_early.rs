// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a test hands the encoder to keep for work it holds back on the GPU.

use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use vulkanalia::prelude::v1_4::*;

use crate::VulkanVideoCodecDevice;

use super::TimelineValueOnTheGpu;

/// A source the GPU reads once `held_back_by` is reached. Let go of before
/// that, it says so and leaks the source, so a test sees an early release
/// without the GPU reading what was destroyed; let go of after, it drops the
/// source once the device is idle.
pub(super) struct SourceLeakedIfLetGoOfEarly<Source> {
    source: ManuallyDrop<Arc<Source>>,
    codec_device: Arc<dyn VulkanVideoCodecDevice>,
    held_back_by: TimelineValueOnTheGpu,
    was_let_go_of_early: Arc<AtomicBool>,
}

impl<Source> SourceLeakedIfLetGoOfEarly<Source> {
    /// The source to keep, and whether it was let go of early. The timeline
    /// of `held_back_by` outlives it.
    pub(super) fn new(
        source: Arc<Source>,
        codec_device: &Arc<dyn VulkanVideoCodecDevice>,
        held_back_by: TimelineValueOnTheGpu,
    ) -> (Arc<Self>, Arc<AtomicBool>) {
        let was_let_go_of_early = Arc::new(AtomicBool::new(false));
        let kept = Arc::new(Self {
            source: ManuallyDrop::new(source),
            codec_device: Arc::clone(codec_device),
            held_back_by,
            was_let_go_of_early: Arc::clone(&was_let_go_of_early),
        });
        (kept, was_let_go_of_early)
    }
}

impl<Source> Drop for SourceLeakedIfLetGoOfEarly<Source> {
    fn drop(&mut self) {
        let reached = unsafe {
            self.codec_device
                .device()
                .get_semaphore_counter_value(self.held_back_by.timeline)
        };
        if !reached.is_ok_and(|reached| reached >= self.held_back_by.value) {
            self.was_let_go_of_early.store(true, Ordering::SeqCst);
            return;
        }
        if self.codec_device.wait_idle().is_ok() {
            // SAFETY: dropped here only, and never used after.
            unsafe { ManuallyDrop::drop(&mut self.source) };
        }
    }
}
