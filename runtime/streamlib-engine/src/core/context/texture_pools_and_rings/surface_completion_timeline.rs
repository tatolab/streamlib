// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The timeline a surface's writes signal as they complete, which a reader on
//! another device or in another process waits on before it reads.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::{Mutex, MutexGuard};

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
///
/// A submission holds the latest value from its submit until it has recorded
/// its own, through [`hold_readers_back_while_submitting`], so a reader asking
/// for the latest write never misses one the queue has already taken.
pub(crate) struct SurfaceCompletionTimeline {
    timeline: Arc<HostVulkanTimelineSemaphore>,
    /// The value the latest submitted write signals; `None` before any write
    /// is submitted.
    value_the_latest_submitted_write_signals: Mutex<Option<u64>>,
    /// Whether the surface's memory was handed out as a raw handle, whose
    /// reader waits on nothing the engine signals: every later write of it is
    /// waited on before its batch is answered.
    exported_as_a_raw_handle: AtomicBool,
}

impl SurfaceCompletionTimeline {
    /// The completion timeline over `timeline`, whose first write signals one
    /// past the value the timeline holds by then.
    pub(crate) fn over(timeline: Arc<HostVulkanTimelineSemaphore>) -> Self {
        Self {
            timeline,
            value_the_latest_submitted_write_signals: Mutex::new(None),
            exported_as_a_raw_handle: AtomicBool::new(false),
        }
    }

    /// Record that the surface's memory was handed out as a raw handle.
    pub(crate) fn note_it_was_exported_as_a_raw_handle(&self) {
        self.exported_as_a_raw_handle.store(true, Ordering::Release);
    }

    /// Whether the surface's memory was handed out as a raw handle.
    pub(crate) fn was_exported_as_a_raw_handle(&self) -> bool {
        self.exported_as_a_raw_handle.load(Ordering::Acquire)
    }

    /// The timeline another process imports with the surface.
    pub(crate) fn timeline(&self) -> &Arc<HostVulkanTimelineSemaphore> {
        &self.timeline
    }

    /// The value a write about to be submitted signals: one past the latest
    /// submitted write's and past the value the timeline has reached. Recorded
    /// only once the write is submitted, through
    /// [`SurfaceCompletionsBeingSubmitted::note_they_were_submitted_once`], so a
    /// refused submit leaves nothing a reader would wait on.
    pub(crate) fn value_for_a_write_being_submitted(&self) -> Result<u64> {
        let value_reached = self.timeline.current_value()?;
        Ok(self
            .value_the_latest_submitted_write_signals
            .lock()
            .unwrap_or(0)
            .max(value_reached)
            + 1)
    }

    /// The value the latest submitted write signals, `None` before any, and
    /// what `read_beside_it` reads in the same moment: no write is submitted
    /// between the two, and none the queue has taken is left out.
    pub(crate) fn latest_submitted_write_and<Read>(
        &self,
        read_beside_it: impl FnOnce() -> Read,
    ) -> (Option<u64>, Read) {
        let latest = self.value_the_latest_submitted_write_signals.lock();
        (*latest, read_beside_it())
    }

    /// The value the latest submitted write signals, `None` before any.
    pub(crate) fn latest_submitted_write(&self) -> Option<u64> {
        *self.value_the_latest_submitted_write_signals.lock()
    }

    /// Whether the timeline has reached `value`, read without blocking.
    pub(crate) fn has_reached(&self, value: u64) -> Result<bool> {
        Ok(self.timeline.current_value()? >= value)
    }

    /// Block at most `longest_wait` until the timeline reaches `value`, the
    /// value a submitted write signals; refused by name past it.
    pub(crate) fn wait_for_the_write_signaling_at_most(
        &self,
        value: u64,
        longest_wait: Duration,
    ) -> Result<()> {
        self.timeline
            .wait(value, longest_wait.as_nanos() as u64)
            .map_err(|refusal| {
                Error::GpuError(format!(
                    "the surface's writes did not complete within {longest_wait:?} (its \
                     produce_done timeline did not reach {value}): {refusal}"
                ))
            })
    }

    /// Block at most `longest_wait` until every write submitted so far has
    /// completed; refused by name past it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn wait_for_every_submitted_write_at_most(
        &self,
        longest_wait: Duration,
    ) -> Result<()> {
        match self.latest_submitted_write() {
            Some(value) => self.wait_for_the_write_signaling_at_most(value, longest_wait),
            None => Ok(()),
        }
    }
}

/// One surface's completion timeline and the value a submission signals on
/// it once its writes of the surface are done.
#[derive(Clone)]
pub(crate) struct SurfaceCompletionSignaled {
    pub(crate) completion_timeline: Arc<SurfaceCompletionTimeline>,
    pub(crate) value: u64,
}

impl SurfaceCompletionSignaled {
    /// Whether the value is signaled on `completion_timeline`.
    pub(crate) fn is_on(&self, completion_timeline: &Arc<SurfaceCompletionTimeline>) -> bool {
        Arc::ptr_eq(&self.completion_timeline, completion_timeline)
    }
}

/// Whether any of `completions_signaled` has been reached on its surface's
/// completion timeline, read without blocking.
pub(crate) fn a_value_signaled_is_reached(
    completions_signaled: &[SurfaceCompletionSignaled],
) -> Result<bool> {
    for signaled in completions_signaled {
        if signaled.completion_timeline.has_reached(signaled.value)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Each completion timeline a submission signals, held from before its submit
/// until it records the value it signals, so no reader of the latest write
/// sees the queue take a write it has not recorded.
#[must_use = "a submission that went through records its values through note_they_were_submitted_once"]
pub(crate) struct SurfaceCompletionsBeingSubmitted<'submission> {
    held: Vec<(MutexGuard<'submission, Option<u64>>, u64)>,
}

impl SurfaceCompletionsBeingSubmitted<'_> {
    /// Run `publish_the_layouts_the_writes_leave`, then record on each
    /// completion timeline that the write signaling its value was submitted,
    /// and let readers of the latest write go on: a reader sees the value of
    /// a write together with the layouts it leaves, never one without the
    /// other. Let go of without this, after a refused submit, each keeps its
    /// earlier value.
    pub(crate) fn note_they_were_submitted_once(
        self,
        publish_the_layouts_the_writes_leave: impl FnOnce(),
    ) {
        publish_the_layouts_the_writes_leave();
        for (mut latest, value) in self.held {
            *latest = Some(latest.map_or(value, |latest| latest.max(value)));
        }
    }
}

/// Hold back every reader of the latest write of each surface
/// `completions_signaled` names until the submission signaling them records
/// its values or is refused. Each timeline is named once.
pub(crate) fn hold_readers_back_while_submitting(
    completions_signaled: &[SurfaceCompletionSignaled],
) -> SurfaceCompletionsBeingSubmitted<'_> {
    SurfaceCompletionsBeingSubmitted {
        held: completions_signaled
            .iter()
            .map(|signaled| {
                (
                    signaled
                        .completion_timeline
                        .value_the_latest_submitted_write_signals
                        .lock(),
                    signaled.value,
                )
            })
            .collect(),
    }
}
