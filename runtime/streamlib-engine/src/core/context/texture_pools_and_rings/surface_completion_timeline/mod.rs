// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The timeline a surface's writes signal as they complete, which a reader on
//! another device or in another process waits on before it reads.

use std::collections::VecDeque;
use std::sync::Arc;
#[cfg(all(test, target_os = "linux"))]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use parking_lot::{Condvar, Mutex, MutexGuard};

use crate::core::{Error, Result};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
use crate::vulkan::rhi::device::device_loss;
pub(crate) use values_reserved_for_later_writes::{
    HasAReservedWriteSubmitted, SurfaceCompletionReserved,
};
use values_reserved_for_later_writes::{ReservedValue, SignalWithNoWrite};

mod values_reserved_for_later_writes;

/// The process id of no process: the kernel's own, on Linux and macOS.
const NO_HELPER_PROCESS: u32 = 0;

/// How long the last holder of a timeline waits for a signal submitted with no
/// write to be done with it.
const LONGEST_A_SIGNAL_WITH_NO_WRITE_IS_WAITED_FOR: Duration = Duration::from_secs(2);

/// A surface's `produce_done` timeline, the one another process imports with
/// the surface, and the value the latest write submitted to the queue signals
/// on it.
///
/// Each submission writing the surface signals the next value as part of that
/// submission. Values are taken and recorded under the lock a submission is
/// made under, so they rise in the queue's submission order, as a timeline's
/// signals must; past the timeline's own count too, so another signaler of the
/// timeline cannot make it go back. A submission holds the latest value until
/// it has recorded its own, through [`hold_readers_back_while_submitting`].
/// A value may be reserved ahead of its write's submission, through
/// [`Self::reserve_the_value_of_a_later_write`].
pub(crate) struct SurfaceCompletionTimeline {
    timeline: Arc<HostVulkanTimelineSemaphore>,
    values: Mutex<ValuesOfACompletionTimeline>,
    /// Told each time a reserved value was submitted or given up.
    fewer_values_are_reserved: Condvar,
    /// Whether the surface's memory was handed out as a raw handle, whose
    /// reader waits on nothing the engine signals: every later write of it is
    /// waited on before its batch is answered.
    exported_as_a_raw_handle: AtomicBool,
    /// The process id of the helper the surface was handed to write, whose own
    /// renderer signals the timeline one past the count it reads;
    /// [`NO_HELPER_PROCESS`] until it is.
    helper_process_that_may_signal_it: AtomicU32,
    /// How many of the next signals with no write a test has the queue refuse.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) signals_with_no_write_still_to_refuse: AtomicUsize,
}

/// Which values of a completion timeline were submitted, and which are to be.
#[derive(Default)]
struct ValuesOfACompletionTimeline {
    /// The value the latest submitted write signals; `None` before any write
    /// is submitted.
    the_latest_submitted_write_signals: Option<u64>,
    /// Each value reserved and not submitted yet, rising.
    reserved: VecDeque<ReservedValue>,
    /// The latest submission signaling a value with no write, which nothing
    /// but the timeline itself holds the semaphore for.
    latest_signal_with_no_write: Option<SignalWithNoWrite>,
    /// Whether the device holds the timeline, to signal what it owes and
    /// until that signal is done with it.
    its_device_holds_it: bool,
}

impl ValuesOfACompletionTimeline {
    fn note_submitted(&mut self, value: u64) {
        self.the_latest_submitted_write_signals =
            self.the_latest_submitted_write_signals.max(Some(value));
    }
}

impl SurfaceCompletionTimeline {
    /// The completion timeline over `timeline`, whose first write signals one
    /// past the value the timeline holds by then.
    pub(crate) fn over(timeline: Arc<HostVulkanTimelineSemaphore>) -> Self {
        Self {
            timeline,
            values: Mutex::default(),
            fewer_values_are_reserved: Condvar::new(),
            exported_as_a_raw_handle: AtomicBool::new(false),
            helper_process_that_may_signal_it: AtomicU32::new(NO_HELPER_PROCESS),
            #[cfg(all(test, target_os = "linux"))]
            signals_with_no_write_still_to_refuse: AtomicUsize::new(0),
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

    /// Record that the surface was handed to the helper process
    /// `helper_process_id` to write, the only one it is ever handed to, so no
    /// value is reserved on the timeline from now on.
    pub(crate) fn note_the_helper_process_may_signal_it(&self, helper_process_id: u32) {
        self.helper_process_that_may_signal_it
            .store(helper_process_id, Ordering::Release);
    }

    /// Whether the surface was handed to the process `process_id` to write.
    pub(crate) fn the_process_may_signal_it(&self, process_id: u32) -> bool {
        process_id != NO_HELPER_PROCESS
            && self
                .helper_process_that_may_signal_it
                .load(Ordering::Acquire)
                == process_id
    }

    /// Whether the surface was ever handed to a helper process to write, so
    /// no value is reserved on the timeline.
    pub(crate) fn another_process_may_signal_it(&self) -> bool {
        self.helper_process_that_may_signal_it
            .load(Ordering::Acquire)
            != NO_HELPER_PROCESS
    }

    /// The timeline another process imports with the surface.
    pub(crate) fn timeline(&self) -> &Arc<HostVulkanTimelineSemaphore> {
        &self.timeline
    }

    /// The value a write about to be submitted signals: one past the latest
    /// submitted write's, past the value the timeline has reached and past
    /// every value reserved. Recorded only once the write is submitted, through
    /// [`SurfaceCompletionsBeingSubmitted::note_they_were_submitted_once`], so a
    /// refused submit leaves nothing a reader would wait on.
    pub(crate) fn value_for_a_write_being_submitted(&self) -> Result<u64> {
        self.value_past_every_other(&self.values.lock())
    }

    /// One past every value of `values` and the value the timeline has
    /// reached. Refused where there is none left.
    fn value_past_every_other(&self, values: &ValuesOfACompletionTimeline) -> Result<u64> {
        device_loss::refuse_where_the_gpu_is_lost()?;
        let value_reached = self.timeline.current_value()?;
        let latest_submitted = values.the_latest_submitted_write_signals.unwrap_or(0);
        let latest_reserved = values.reserved.back().map_or(0, |latest| latest.value);
        value_reached
            .max(latest_submitted)
            .max(latest_reserved)
            .checked_add(1)
            .ok_or_else(|| {
                Error::GpuError(
                    "the surface's produce_done timeline can signal no later write: it stands at \
                     its last value, where the GPU driver leaves it once a process that could \
                     signal it ends without letting go of it"
                        .to_string(),
                )
            })
    }

    /// The value the latest submitted write signals, `None` before any, and
    /// what `read_beside_it` reads in the same moment: no write is submitted
    /// between the two, and none the queue has taken is left out.
    pub(crate) fn latest_submitted_write_and<Read>(
        &self,
        read_beside_it: impl FnOnce() -> Read,
    ) -> (Option<u64>, Read) {
        let values = self.values.lock();
        (values.the_latest_submitted_write_signals, read_beside_it())
    }

    /// The value the latest submitted write signals, `None` before any.
    pub(crate) fn latest_submitted_write(&self) -> Option<u64> {
        self.values.lock().the_latest_submitted_write_signals
    }

    /// Whether the timeline has reached `value`, read without blocking.
    pub(crate) fn has_reached(&self, value: u64) -> Result<bool> {
        Ok(self.timeline.current_value()? >= value)
    }

    /// Block at most `longest_wait` until the timeline reaches `value`, the
    /// value a submitted write signals; refused by name past it, and at once
    /// where the GPU is lost.
    pub(crate) fn wait_for_the_write_signaling_at_most(
        &self,
        value: u64,
        longest_wait: Duration,
    ) -> Result<()> {
        device_loss::refuse_where_the_gpu_is_lost()?;
        self.timeline
            .wait(value, longest_wait.as_nanos() as u64)
            .map_err(|refusal| {
                if let Err(lost) = device_loss::refuse_where_the_gpu_is_lost() {
                    return lost;
                }
                Error::GpuError(format!(
                    "the surface's writes did not complete within {longest_wait:?} (its \
                     produce_done timeline did not reach {value}): {refusal}"
                ))
            })
    }

    /// Block at most `longest_wait` until every write submitted so far has
    /// completed; refused by name past it.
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

impl Drop for SurfaceCompletionTimeline {
    /// A signal submitted with no write holds the semaphore through nothing
    /// else, so the last holder of the timeline outlasts it, or leaks the
    /// semaphore rather than destroy one the queue still signals.
    fn drop(&mut self) {
        let Some(signal) = self.values.get_mut().latest_signal_with_no_write.take() else {
            return;
        };
        if let Err(refusal) = signal
            .wait_until_the_queue_is_done_at_most(LONGEST_A_SIGNAL_WITH_NO_WRITE_IS_WAITED_FOR)
        {
            tracing::warn!(%refusal, "a surface's completion timeline is leaked");
            std::mem::forget(Arc::clone(&self.timeline));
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
    held: Vec<CompletionTimelineBeingSignaled<'submission>>,
}

/// A completion timeline held while a submission signals `signaled` on it.
struct CompletionTimelineBeingSignaled<'submission> {
    completion_timeline: &'submission Arc<SurfaceCompletionTimeline>,
    values: MutexGuard<'submission, ValuesOfACompletionTimeline>,
    signaled: Vec<u64>,
}

impl CompletionTimelineBeingSignaled<'_> {
    /// Refuse the submission where it signals a value past one reserved for a
    /// write it does not submit, one given up, or one the queue was already
    /// handed.
    fn refuse_a_value_out_of_its_turn(&self) -> Result<()> {
        device_loss::refuse_where_the_gpu_is_lost()?;
        let (Some(lowest), Some(highest)) =
            (self.signaled.iter().min(), self.signaled.iter().max())
        else {
            return Ok(());
        };
        if let Some(latest) = self.values.the_latest_submitted_write_signals
            && *lowest <= latest
        {
            return Err(Error::GpuError(format!(
                "a surface's write was to signal {lowest}, and {latest} was submitted already: \
                 its value was given up or signaled before"
            )));
        }
        if let Some(given_up) = self
            .values
            .reserved
            .iter()
            .find(|reserved| reserved.given_up && self.signaled.contains(&reserved.value))
        {
            return Err(Error::GpuError(format!(
                "a surface's write was to signal {}, which was given up: it is signaled with no \
                 write",
                given_up.value
            )));
        }
        let passed_over = self.values.reserved.iter().find(|reserved| {
            !reserved.given_up
                && reserved.value < *highest
                && !self.signaled.contains(&reserved.value)
        });
        match passed_over {
            Some(reserved) => Err(Error::GpuError(format!(
                "a surface's write signaling {highest} was to be submitted ahead of the one \
                 signaling {}, reserved before it",
                reserved.value
            ))),
            None => Ok(()),
        }
    }

    /// Record each value signaled as submitted, and signal what was given up
    /// behind them.
    fn note_its_values_were_submitted(mut self) {
        let Some(highest) = self.signaled.iter().copied().max() else {
            return;
        };
        self.values.note_submitted(highest);
        self.values
            .reserved
            .retain(|reserved| reserved.value > highest);
        self.completion_timeline
            .signal_or_owe_what_was_given_up(&mut self.values);
        self.completion_timeline
            .fewer_values_are_reserved
            .notify_all();
    }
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
        for timeline in self.held {
            timeline.note_its_values_were_submitted();
        }
    }
}

/// Hold back every reader of the latest write of each surface
/// `completions_signaled` names until the submission signaling them records
/// its values or is refused. A timeline the submission signals more than once
/// is named with each value. Refused, with nothing to be submitted, where one
/// of the values is past one reserved for a write not in the submission, was
/// given up and waits to be signaled with no write, or was submitted already,
/// as one given up is once it is signaled.
///
/// The timelines are held in the order of their addresses, whatever order
/// they are named in, so two submissions holding several never each wait for
/// one the other holds. A value given up or owed holds its one timeline and
/// takes no other, and what is taken under a timeline, the queue's lock, what
/// the device owes and a registration's state, takes no timeline.
pub(crate) fn hold_readers_back_while_submitting(
    completions_signaled: &[SurfaceCompletionSignaled],
) -> Result<SurfaceCompletionsBeingSubmitted<'_>> {
    let mut by_address: Vec<&SurfaceCompletionSignaled> = completions_signaled.iter().collect();
    by_address.sort_by_key(|signaled| Arc::as_ptr(&signaled.completion_timeline).addr());
    let mut held: Vec<CompletionTimelineBeingSignaled<'_>> = Vec::with_capacity(by_address.len());
    for signaled in by_address {
        match held.last_mut() {
            Some(held) if signaled.is_on(held.completion_timeline) => {
                held.signaled.push(signaled.value);
            }
            _ => held.push(CompletionTimelineBeingSignaled {
                completion_timeline: &signaled.completion_timeline,
                values: signaled.completion_timeline.values.lock(),
                signaled: vec![signaled.value],
            }),
        }
    }
    for timeline in &held {
        timeline.refuse_a_value_out_of_its_turn()?;
    }
    Ok(SurfaceCompletionsBeingSubmitted { held })
}
