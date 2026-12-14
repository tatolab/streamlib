// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The timeline a surface's writes signal as they complete, which a reader on
//! another device or in another process waits on before it reads.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use crate::core::{Error, Result};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// A surface's `produce_done` timeline, the one another process imports with
/// the surface, and the value the latest write submitted to the queue signals
/// on it.
///
/// Each submission writing the surface signals the next value as part of that
/// submission, so the value it was handed is reached exactly when the GPU has
/// finished the write. Values are taken and recorded under the lock a
/// submission is made under, so they rise in the queue's submission order, as
/// a timeline's signals must. The next value is past the timeline's own count
/// too, so another signaler of the timeline cannot make it go back.
pub(crate) struct SurfaceCompletionTimeline {
    timeline: Arc<HostVulkanTimelineSemaphore>,
    value_the_latest_submitted_write_signals: AtomicU64,
    /// Whether every frame of the surface a reader receives names the value
    /// its write signals: the frame's GPU pool slot descriptor carries it. A
    /// surface whose frames cross without one, a one-off acquisition or a
    /// slot no claim table covers, is read through a checkout that names no
    /// value, so a write of it is waited on before its frame is handed off.
    each_frame_names_its_completion_value: AtomicBool,
}

impl SurfaceCompletionTimeline {
    /// The completion timeline over `timeline`, counting on from the value it
    /// already holds; its frames name no completion value until
    /// [`Self::note_each_frame_names_its_completion_value`].
    pub(crate) fn over(timeline: Arc<HostVulkanTimelineSemaphore>) -> Result<Self> {
        let value_reached = timeline.current_value()?;
        Ok(Self {
            timeline,
            value_the_latest_submitted_write_signals: AtomicU64::new(value_reached),
            each_frame_names_its_completion_value: AtomicBool::new(false),
        })
    }

    /// The timeline another process imports with the surface.
    pub(crate) fn timeline(&self) -> &Arc<HostVulkanTimelineSemaphore> {
        &self.timeline
    }

    /// The value a write about to be submitted signals: one past the latest
    /// submitted write's and past the value the timeline has reached. Recorded
    /// only once the write is submitted, through
    /// [`Self::note_a_write_submitted_signaling`], so a refused submit leaves
    /// nothing a reader would wait on.
    pub(crate) fn value_for_a_write_being_submitted(&self) -> Result<u64> {
        let value_reached = self.timeline.current_value()?;
        Ok(self
            .value_the_latest_submitted_write_signals
            .load(Ordering::Acquire)
            .max(value_reached)
            + 1)
    }

    /// Record that a submitted write signals `value`.
    pub(crate) fn note_a_write_submitted_signaling(&self, value: u64) {
        self.value_the_latest_submitted_write_signals
            .fetch_max(value, Ordering::AcqRel);
    }

    /// Record that every frame of the surface a reader receives from now on
    /// names the value its write signals.
    pub(crate) fn note_each_frame_names_its_completion_value(&self) {
        self.each_frame_names_its_completion_value
            .store(true, Ordering::Release);
    }

    /// Whether every frame of the surface a reader receives names the value
    /// its write signals.
    pub(crate) fn each_frame_names_its_completion_value(&self) -> bool {
        self.each_frame_names_its_completion_value
            .load(Ordering::Acquire)
    }

    /// Block at most `longest_wait` until every write submitted so far has
    /// completed; refused by name past it.
    pub(crate) fn wait_for_every_submitted_write_at_most(
        &self,
        longest_wait: Duration,
    ) -> Result<()> {
        let value = self
            .value_the_latest_submitted_write_signals
            .load(Ordering::Acquire);
        self.timeline
            .wait(value, longest_wait.as_nanos() as u64)
            .map_err(|refusal| {
                Error::GpuError(format!(
                    "the surface's writes did not complete within {longest_wait:?} (its \
                     produce_done timeline did not reach {value}): {refusal}"
                ))
            })
    }
}

/// One surface's completion timeline and the value a submission signals on
/// it once its writes of the surface are done.
pub(crate) struct SurfaceCompletionSignaled {
    pub(crate) completion_timeline: Arc<SurfaceCompletionTimeline>,
    pub(crate) value: u64,
}

impl SurfaceCompletionSignaled {
    /// Record on the surface's completion timeline that the write signaling
    /// this value was submitted.
    pub(crate) fn note_it_was_submitted(&self) {
        self.completion_timeline
            .note_a_write_submitted_signaling(self.value);
    }
}
