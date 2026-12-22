// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The timeline a surface's writes signal as they complete, which a reader on
//! another device or in another process waits on before it reads.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex, MutexGuard};

use crate::core::{Error, Result};
use crate::vulkan::rhi::{
    HostVulkanDevice, HostVulkanTimelineSemaphore, OwesATimelineSignal, TimelineSignalStillOwed,
};

/// How long the last holder of a timeline waits for a signal submitted with no
/// write to be done with it.
const LONGEST_A_SIGNAL_WITH_NO_WRITE_IS_WAITED_FOR: Duration = Duration::from_secs(2);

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
///
/// A value may be reserved ahead of its write's submission, for a reader told
/// of it by then. Reserved values reach the queue in the order they were
/// reserved: a submission signaling a value past one still reserved is
/// refused, and a value given up, its write never submitted, is signaled with
/// no write once every value reserved before it was submitted. One neither the
/// queue nor the CPU can signal yet is owed, and its device has it signaled
/// again and again until it is, or until the device is known lost: from then on
/// every wait and every submission naming the timeline is refused by name.
pub(crate) struct SurfaceCompletionTimeline {
    timeline: Arc<HostVulkanTimelineSemaphore>,
    values: Mutex<ValuesOfACompletionTimeline>,
    /// Told each time a reserved value was submitted or given up.
    fewer_values_are_reserved: Condvar,
    /// Whether the surface's memory was handed out as a raw handle, whose
    /// reader waits on nothing the engine signals: every later write of it is
    /// waited on before its batch is answered.
    exported_as_a_raw_handle: AtomicBool,
    /// How a test has the queue refuse each next signal with no write.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) the_next_signals_with_no_write_are_refused: Mutex<VecDeque<SignalRefusedByATest>>,
}

/// Why a test has the queue refuse a signal.
#[cfg(all(test, target_os = "linux"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SignalRefusedByATest {
    TheDeviceIsLost,
    TheQueueIsOutOfMemory,
}

/// Which values of a completion timeline were submitted, and which are to be.
#[derive(Default)]
struct ValuesOfACompletionTimeline {
    /// The value the latest submitted write signals; `None` before any write
    /// is submitted.
    the_latest_submitted_write_signals: Option<u64>,
    /// Each value reserved and not submitted yet, rising.
    reserved: VecDeque<ReservedValue>,
    /// The latest value the queue was handed with no write, which nothing but
    /// the timeline itself holds the semaphore for.
    latest_signaled_with_no_write: Option<u64>,
    /// Whether the device holds the timeline, to signal what it owes and
    /// until that signal is done with it.
    its_device_holds_it: bool,
    /// Whether the device was found lost with a value of the timeline given
    /// up, which nothing signals any more.
    the_device_is_lost: bool,
}

/// Has the write a value is reserved for submitted now, however often it is
/// asked, whoever asks holding no lock a submission is made under.
pub(crate) type HasAReservedWriteSubmittedNow = Arc<dyn Fn() + Send + Sync>;

struct ReservedValue {
    value: u64,
    /// The device that signals the value where it is given up.
    device: Weak<HostVulkanDevice>,
    have_its_write_submitted_now: HasAReservedWriteSubmittedNow,
    /// Whether no write will signal it any more.
    given_up: bool,
}

/// Why the queue refused a signal with no write.
struct SignalRefused {
    refusal: Error,
    device_is_lost: bool,
}

/// What became of a value given up.
enum WhatBecameOfAValueGivenUp {
    Signaled,
    Owed,
    LostWithItsDevice,
}

impl ValuesOfACompletionTimeline {
    fn refuse_a_lost_device(&self) -> Result<()> {
        if self.the_device_is_lost {
            return Err(Error::GpuError(
                "the GPU device is lost, and with it a write of the surface readers were told of"
                    .into(),
            ));
        }
        Ok(())
    }

    /// The first value below `value` still reserved for a write.
    fn first_reserved_for_a_write_before(&self, value: u64) -> Option<u64> {
        self.reserved
            .iter()
            .find(|reserved| !reserved.given_up)
            .map(|reserved| reserved.value)
            .filter(|reserved| *reserved < value)
    }

    fn latest_reserved_for_a_write(&self) -> Option<u64> {
        self.reserved
            .iter()
            .rev()
            .find(|reserved| !reserved.given_up)
            .map(|reserved| reserved.value)
    }

    fn what_has_each_reserved_write_submitted(&self) -> Vec<HasAReservedWriteSubmittedNow> {
        self.reserved
            .iter()
            .filter(|reserved| !reserved.given_up)
            .map(|reserved| Arc::clone(&reserved.have_its_write_submitted_now))
            .collect()
    }

    /// Take the values given up that no value reserved for a write is before
    /// off those reserved: the highest, whose signal reaches them all.
    fn take_what_was_given_up_first(&mut self) -> Option<ReservedValue> {
        let mut highest = None;
        while self
            .reserved
            .front()
            .is_some_and(|reserved| reserved.given_up)
        {
            highest = self.reserved.pop_front();
        }
        highest
    }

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
            #[cfg(all(test, target_os = "linux"))]
            the_next_signals_with_no_write_are_refused: Mutex::default(),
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
    /// submitted write's, past the value the timeline has reached and past
    /// every value reserved. Recorded
    /// only once the write is submitted, through
    /// [`SurfaceCompletionsBeingSubmitted::note_they_were_submitted_once`], so a
    /// refused submit leaves nothing a reader would wait on.
    pub(crate) fn value_for_a_write_being_submitted(&self) -> Result<u64> {
        self.value_past_every_other(&self.values.lock())
    }

    /// One past every value of `values` and the value the timeline has
    /// reached.
    fn value_past_every_other(&self, values: &ValuesOfACompletionTimeline) -> Result<u64> {
        values.refuse_a_lost_device()?;
        let value_reached = self.timeline.current_value()?;
        let latest_submitted = values.the_latest_submitted_write_signals.unwrap_or(0);
        let latest_reserved = values.reserved.back().map_or(0, |latest| latest.value);
        Ok(value_reached.max(latest_submitted).max(latest_reserved) + 1)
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
    /// where the device was found lost short of it.
    pub(crate) fn wait_for_the_write_signaling_at_most(
        &self,
        value: u64,
        longest_wait: Duration,
    ) -> Result<()> {
        if let Err(lost) = self.values.lock().refuse_a_lost_device() {
            return match self.has_reached(value) {
                Ok(true) => Ok(()),
                _ => Err(lost),
            };
        }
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

    /// Give up the value `value` where it is still reserved: signaled with no
    /// write now, or once the last value reserved for a write before it is
    /// submitted or given up.
    fn give_up(self: &Arc<Self>, value: u64) {
        let mut values = self.values.lock();
        let Some(reserved) = values
            .reserved
            .iter_mut()
            .find(|reserved| reserved.value == value)
        else {
            return;
        };
        reserved.given_up = true;
        self.signal_what_was_given_up_first(&mut values);
        drop(values);
        self.fewer_values_are_reserved.notify_all();
    }

    /// Signal the values of `values` given up that no value reserved for a
    /// write is before. Where that can't be done yet the device is left to
    /// have them signaled.
    fn signal_what_was_given_up_first(self: &Arc<Self>, values: &mut ValuesOfACompletionTimeline) {
        if let Some(device) = self.signal_what_can_be_of_what_was_given_up(values)
            && !std::mem::replace(&mut values.its_device_holds_it, true)
        {
            let owes: Arc<dyn OwesATimelineSignal> = Arc::clone(self) as _;
            device.have_what_is_owed_signaled(owes);
        }
    }

    /// Signal the values of `values` given up that no value reserved for a
    /// write is before, answering the device that owes them where neither the
    /// queue nor the CPU can yet.
    fn signal_what_can_be_of_what_was_given_up(
        &self,
        values: &mut ValuesOfACompletionTimeline,
    ) -> Option<Arc<HostVulkanDevice>> {
        let given_up = values.take_what_was_given_up_first()?;
        // A device gone has no reader left to tell.
        let device = given_up.device.upgrade()?;
        match self.signal_with_no_write(
            &device,
            given_up.value,
            values.the_latest_submitted_write_signals,
        ) {
            WhatBecameOfAValueGivenUp::Signaled => {
                values.note_submitted(given_up.value);
                values.latest_signaled_with_no_write = Some(given_up.value);
                None
            }
            WhatBecameOfAValueGivenUp::Owed => {
                values.reserved.push_front(given_up);
                Some(device)
            }
            WhatBecameOfAValueGivenUp::LostWithItsDevice => {
                values.the_device_is_lost = true;
                values.reserved.clear();
                None
            }
        }
    }

    /// Signal `value` from the queue once the write signaling
    /// `latest_submitted` completed, or, where the queue refuses, from the CPU
    /// once that write has: a host signal must be below every signal pending
    /// on the queue, so none is made past one, on a lost device neither.
    fn signal_with_no_write(
        &self,
        device: &HostVulkanDevice,
        value: u64,
        latest_submitted: Option<u64>,
    ) -> WhatBecameOfAValueGivenUp {
        let Err(SignalRefused {
            refusal,
            device_is_lost,
        }) = self.submit_a_signal_with_no_write(device, value, latest_submitted)
        else {
            return WhatBecameOfAValueGivenUp::Signaled;
        };
        let no_signal_is_pending = latest_submitted
            .is_none_or(|latest_submitted| self.has_reached(latest_submitted).unwrap_or(false));
        if no_signal_is_pending
            && (self.has_reached(value).unwrap_or(false)
                || self.timeline.signal_host(value).is_ok())
        {
            return WhatBecameOfAValueGivenUp::Signaled;
        }
        if device_is_lost {
            tracing::error!(
                value,
                %refusal,
                "a surface's completion value whose write was never submitted is lost with the \
                 GPU device"
            );
            WhatBecameOfAValueGivenUp::LostWithItsDevice
        } else {
            tracing::debug!(
                value,
                %refusal,
                "a surface's completion value whose write was never submitted is owed"
            );
            WhatBecameOfAValueGivenUp::Owed
        }
    }

    fn submit_a_signal_with_no_write(
        &self,
        device: &HostVulkanDevice,
        value: u64,
        latest_submitted: Option<u64>,
    ) -> std::result::Result<(), SignalRefused> {
        #[cfg(all(test, target_os = "linux"))]
        if let Some(refused) = self
            .the_next_signals_with_no_write_are_refused
            .lock()
            .pop_front()
        {
            return Err(SignalRefused {
                refusal: Error::GpuError(format!("a test: {refused:?}")),
                device_is_lost: refused == SignalRefusedByATest::TheDeviceIsLost,
            });
        }
        device
            .submit_a_timeline_signal_with_no_work(&self.timeline, value, latest_submitted)
            .map_err(|refusal| SignalRefused {
                refusal,
                device_is_lost: device.refuse_where_it_is_lost().is_err(),
            })
    }
}

impl SurfaceCompletionTimeline {
    /// Reserve the value a write to be submitted later through `device`
    /// signals, past every value taken before it.
    /// `have_its_write_submitted_now` is asked by whoever outside that
    /// submission reads or writes the surface. Called under the lock that
    /// write's submission is made under, as
    /// [`Self::value_for_a_write_being_submitted`] is.
    // Unused while every value is taken as its write is submitted.
    #[cfg_attr(not(all(test, target_os = "linux")), expect(dead_code))]
    pub(crate) fn reserve_the_value_of_a_later_write(
        self: &Arc<Self>,
        device: &Arc<HostVulkanDevice>,
        have_its_write_submitted_now: HasAReservedWriteSubmittedNow,
    ) -> Result<SurfaceCompletionReserved> {
        let mut values = self.values.lock();
        let value = self.value_past_every_other(&values)?;
        values.reserved.push_back(ReservedValue {
            value,
            device: Arc::downgrade(device),
            have_its_write_submitted_now,
            given_up: false,
        });
        Ok(SurfaceCompletionReserved(SurfaceCompletionSignaled {
            completion_timeline: Arc::clone(self),
            value,
        }))
    }

    /// Whether a value is reserved for a write not submitted yet.
    pub(crate) fn a_write_is_reserved(&self) -> bool {
        self.values
            .lock()
            .first_reserved_for_a_write_before(u64::MAX)
            .is_some()
    }

    /// The latest write submitted or, past it, one reserved, read without
    /// having it submitted.
    pub(crate) fn latest_write_submitted_or_reserved(&self) -> Option<u64> {
        let values = self.values.lock();
        values
            .latest_reserved_for_a_write()
            .or(values.the_latest_submitted_write_signals)
    }

    /// Have every write reserved so far submitted now, without waiting for it,
    /// answering the value the latest write signals, those included, for a
    /// reader that waits for the value itself.
    pub(crate) fn latest_write_having_those_reserved_submitted(&self) -> Option<u64> {
        let (latest, have_each_submitted_now) = {
            let values = self.values.lock();
            (
                values.latest_reserved_for_a_write(),
                values.what_has_each_reserved_write_submitted(),
            )
        };
        for have_it_submitted_now in have_each_submitted_now {
            have_it_submitted_now();
        }
        latest.or_else(|| self.latest_submitted_write())
    }

    /// Have every write reserved so far submitted now, and block at most
    /// `longest_wait` until each is submitted or given up; refused by name
    /// past it. Never called under the lock a submission is made under.
    pub(crate) fn have_the_reserved_writes_submitted_within(
        &self,
        longest_wait: Duration,
    ) -> Result<()> {
        if !self.a_write_is_reserved() {
            return Ok(());
        }
        match self.latest_write_having_those_reserved_submitted() {
            Some(latest) => self
                .wait_until_none_is_reserved_before_at_most(latest.saturating_add(1), longest_wait),
            None => Ok(()),
        }
    }

    /// Block at most `longest_wait` until no value before `value` is reserved
    /// for a write, so that `value` may be submitted; refused by name past it.
    /// Never called under the lock a submission is made under, which the
    /// write waited for may need.
    pub(crate) fn wait_until_none_is_reserved_before_at_most(
        &self,
        value: u64,
        longest_wait: Duration,
    ) -> Result<()> {
        let until = Instant::now() + longest_wait;
        let mut values = self.values.lock();
        values.refuse_a_lost_device()?;
        while let Some(earlier) = values.first_reserved_for_a_write_before(value) {
            if self
                .fewer_values_are_reserved
                .wait_until(&mut values, until)
                .timed_out()
                && values.first_reserved_for_a_write_before(value).is_some()
            {
                return Err(Error::GpuError(format!(
                    "a surface's write signaling {earlier}, reserved and not submitted, was \
                     waited for {longest_wait:?} by what reads or writes the surface after it"
                )));
            }
        }
        values.refuse_a_lost_device()
    }
}

impl OwesATimelineSignal for SurfaceCompletionTimeline {
    fn signal_what_it_owes(&self) -> TimelineSignalStillOwed {
        let mut values = self.values.lock();
        let still_owed = self
            .signal_what_can_be_of_what_was_given_up(&mut values)
            .is_some();
        // Held past its signal too, or the last holder's drop would block
        // whoever has what is owed signaled.
        values.its_device_holds_it = still_owed
            || (!values.the_device_is_lost
                && values
                    .latest_signaled_with_no_write
                    .is_some_and(|value| !self.has_reached(value).unwrap_or(true)));
        let still_owed = TimelineSignalStillOwed(values.its_device_holds_it);
        drop(values);
        self.fewer_values_are_reserved.notify_all();
        still_owed
    }
}

impl Drop for SurfaceCompletionTimeline {
    /// A signal submitted with no write holds the semaphore through nothing
    /// else, so the last holder of the timeline outlasts it, or leaks the
    /// semaphore rather than destroy one the queue still signals.
    fn drop(&mut self) {
        let Some(value) = self.values.get_mut().latest_signaled_with_no_write else {
            return;
        };
        if let Err(refusal) = self.wait_for_the_write_signaling_at_most(
            value,
            LONGEST_A_SIGNAL_WITH_NO_WRITE_IS_WAITED_FOR,
        ) {
            tracing::warn!(value, %refusal, "a surface's completion timeline is leaked");
            std::mem::forget(Arc::clone(&self.timeline));
        }
    }
}

/// A value reserved on a surface's completion timeline, which a reader may be
/// told of before the write signaling it is submitted.
///
/// Dropped before that write is submitted, it is given up: the queue signals
/// it with no write, so whoever was told of it goes on. Dropped after, it
/// does nothing. It takes the timeline's lock, so it is never dropped while
/// this thread holds the timeline through
/// [`hold_readers_back_while_submitting`].
#[must_use = "a reserved value let go of is signaled with no write"]
pub(crate) struct SurfaceCompletionReserved(SurfaceCompletionSignaled);

#[cfg_attr(not(all(test, target_os = "linux")), expect(dead_code))]
impl SurfaceCompletionReserved {
    /// The value reserved, and the timeline it is signaled on.
    pub(crate) fn signaled(&self) -> &SurfaceCompletionSignaled {
        &self.0
    }
}

impl Drop for SurfaceCompletionReserved {
    fn drop(&mut self) {
        self.0.completion_timeline.give_up(self.0.value);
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
    /// write it does not submit.
    fn refuse_a_value_past_one_reserved(&self) -> Result<()> {
        self.values.refuse_a_lost_device()?;
        let Some(highest) = self.signaled.iter().max() else {
            return Ok(());
        };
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
            .signal_what_was_given_up_first(&mut self.values);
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
/// of the values is past one reserved for a write not in the submission.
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
        timeline.refuse_a_value_past_one_reserved()?;
    }
    Ok(SurfaceCompletionsBeingSubmitted { held })
}
