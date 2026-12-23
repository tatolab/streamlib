// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The values of a surface's completion timeline reserved ahead of their
//! writes' submissions: each is signaled, by its write or with none.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use super::{SurfaceCompletionSignaled, SurfaceCompletionTimeline, ValuesOfACompletionTimeline};
use crate::core::{Error, Result};
use crate::vulkan::rhi::device::device_loss;
use crate::vulkan::rhi::{
    HostVulkanDevice, HostVulkanQueueSubmissionsSnapshot, OwesATimelineSignal,
    WhetherToAskForWhatIsOwedAgain,
};

/// What submits the write a value is reserved for.
pub(crate) trait HasAReservedWriteSubmitted: Send + Sync {
    /// Have the write submitted now, however often it is asked. It only hands
    /// the work to another thread and never blocks: the asker may be the one
    /// thread that answers every helper process. The asker holds no lock a
    /// submission is made under.
    fn have_the_reserved_write_submitted_now(&self);
}

pub(super) struct ReservedValue {
    pub(super) value: u64,
    /// The device that signals the value where it is given up.
    device: Weak<HostVulkanDevice>,
    /// Weak, since what submits the write holds the [`SurfaceCompletionReserved`]
    /// that holds the timeline.
    submits_its_write: Weak<dyn HasAReservedWriteSubmitted>,
    /// Whether no write will signal it any more.
    pub(super) given_up: bool,
}

/// A queue submission signaling a value with no write. The queue may still be
/// using the semaphore as it reaches the value, so whoever keeps the semaphore
/// for it waits for the submission.
pub(super) struct SignalWithNoWrite {
    submission: HostVulkanQueueSubmissionsSnapshot,
    /// Weak: a device gone waited for its queues first.
    device: Weak<HostVulkanDevice>,
}

impl SignalWithNoWrite {
    fn the_queue_is_done(&self) -> Result<bool> {
        match self.device.upgrade() {
            Some(device) => {
                device.every_queue_submission_in_snapshot_has_completed(&self.submission)
            }
            None => Ok(true),
        }
    }

    /// Block at most `longest_wait` until the queue is done with the
    /// submission; refused past it, and where the GPU is lost.
    pub(super) fn wait_until_the_queue_is_done_at_most(
        &self,
        longest_wait: Duration,
    ) -> Result<()> {
        let Some(device) = self.device.upgrade() else {
            return Ok(());
        };
        device_loss::refuse_where_the_gpu_is_lost()?;
        if device.wait_for_every_queue_submission_in_snapshot(&self.submission, longest_wait)? {
            Ok(())
        } else {
            Err(Error::GpuError(format!(
                "the queue was not done with a signal with no write within {longest_wait:?}"
            )))
        }
    }
}

/// What became of a value given up.
enum WhatBecameOfAValueGivenUp {
    /// Handed to the queue, which signals it in the submission named.
    SignaledByTheQueue(HostVulkanQueueSubmissionsSnapshot),
    SignaledByTheCpu,
    Owed,
    LostWithTheGpu,
}

impl ValuesOfACompletionTimeline {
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

    /// What submits each reserved write, where it is still there. Let go of
    /// once the values are: the last holder may hold values of this timeline,
    /// which it gives up as it goes.
    fn what_submits_each_reserved_write(&self) -> Vec<Arc<dyn HasAReservedWriteSubmitted>> {
        self.reserved
            .iter()
            .filter(|reserved| !reserved.given_up)
            .filter_map(|reserved| reserved.submits_its_write.upgrade())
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
}

impl SurfaceCompletionTimeline {
    /// Reserve the value a write to be submitted later through `device`
    /// signals, past every value taken before it, for a reader told of it by
    /// then. `submits_its_write` is asked by whoever outside that submission
    /// reads or writes the surface.
    ///
    /// Called under the lock that write's submission is made under, as
    /// [`Self::value_for_a_write_being_submitted`] is, which this can't check:
    /// a submission that found nothing reserved holds that lock until it is
    /// made, and a value reserved meanwhile would put it out of its turn.
    ///
    /// Reserved values reach the queue in the order they were reserved: a
    /// submission signaling a value past one still reserved is refused, and a
    /// value given up, its write never submitted, is signaled with no write
    /// once every value reserved before it was submitted. One neither the queue
    /// nor the CPU can signal yet is owed, and its device has it signaled again
    /// and again until it is, or until the GPU is lost.
    ///
    /// Refused on a surface another process may signal the timeline of: it
    /// signals one past the count it reads, which may be the value reserved.
    pub(crate) fn reserve_the_value_of_a_later_write(
        self: &Arc<Self>,
        device: &Arc<HostVulkanDevice>,
        submits_its_write: Weak<dyn HasAReservedWriteSubmitted>,
    ) -> Result<SurfaceCompletionReserved> {
        if self.another_process_may_signal_it() {
            return Err(Error::GpuError(
                "no completion value is reserved on a surface a helper process acquired to write \
                 itself: its own renderer may signal the same value"
                    .into(),
            ));
        }
        let mut values = self.values.lock();
        let value = self.value_past_every_other(&values)?;
        values.reserved.push_back(ReservedValue {
            value,
            device: Arc::downgrade(device),
            submits_its_write,
            given_up: false,
        });
        Ok(SurfaceCompletionReserved(SurfaceCompletionSignaled {
            completion_timeline: Arc::clone(self),
            value,
        }))
    }

    /// Whether a value can be reserved on the timeline: no other process may
    /// signal it, and no write is reserved on it already.
    pub(crate) fn takes_a_reservation(&self) -> bool {
        !self.another_process_may_signal_it() && !self.a_write_is_reserved()
    }

    /// Whether a value is reserved for a write not submitted yet.
    pub(crate) fn a_write_is_reserved(&self) -> bool {
        self.values.lock().latest_reserved_for_a_write().is_some()
    }

    /// Whether a value none of `ours` names is reserved for a write not
    /// submitted yet.
    pub(crate) fn a_write_is_reserved_besides(
        self: &Arc<Self>,
        ours: &[SurfaceCompletionSignaled],
    ) -> bool {
        self.values.lock().reserved.iter().any(|reserved| {
            !reserved.given_up
                && !ours
                    .iter()
                    .any(|ours| ours.value == reserved.value && ours.is_on(self))
        })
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
        let (latest, what_submits_each) = {
            let values = self.values.lock();
            (
                values.latest_reserved_for_a_write(),
                values.what_submits_each_reserved_write(),
            )
        };
        for submits_it in what_submits_each {
            submits_it.have_the_reserved_write_submitted_now();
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
    /// for a write, so that `value` may be submitted; refused by name past it,
    /// and where the GPU is lost. Never called under the lock a submission is
    /// made under, which the write waited for may need.
    pub(crate) fn wait_until_none_is_reserved_before_at_most(
        &self,
        value: u64,
        longest_wait: Duration,
    ) -> Result<()> {
        device_loss::refuse_where_the_gpu_is_lost()?;
        let until = Instant::now() + longest_wait;
        let mut values = self.values.lock();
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
        device_loss::refuse_where_the_gpu_is_lost()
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
        self.signal_or_owe_what_was_given_up(&mut values);
        drop(values);
        self.fewer_values_are_reserved.notify_all();
    }

    /// [`Self::signal_what_was_given_up`], leaving what can't be signaled yet
    /// to the device, which has it signaled.
    pub(super) fn signal_or_owe_what_was_given_up(
        self: &Arc<Self>,
        values: &mut ValuesOfACompletionTimeline,
    ) {
        if let Some(device) = self.signal_what_was_given_up(values)
            && !std::mem::replace(&mut values.its_device_holds_it, true)
        {
            let owes: Arc<dyn OwesATimelineSignal> = Arc::clone(self) as _;
            device.have_what_is_owed_signaled(owes);
        }
    }

    /// Signal the values of `values` given up that no value reserved for a
    /// write is before, answering the device that owes them where neither the
    /// queue nor the CPU can yet.
    fn signal_what_was_given_up(
        &self,
        values: &mut ValuesOfACompletionTimeline,
    ) -> Option<Arc<HostVulkanDevice>> {
        let given_up = values.take_what_was_given_up_first()?;
        // A device gone has no reader left to tell.
        let device = given_up.device.upgrade()?;
        match self.signal_from_the_queue_or_else_the_cpu(
            &device,
            given_up.value,
            values.the_latest_submitted_write_signals,
        ) {
            WhatBecameOfAValueGivenUp::SignaledByTheQueue(submission) => {
                values.note_submitted(given_up.value);
                values.latest_signal_with_no_write = Some(SignalWithNoWrite {
                    submission,
                    device: given_up.device,
                });
                None
            }
            WhatBecameOfAValueGivenUp::SignaledByTheCpu => {
                values.note_submitted(given_up.value);
                None
            }
            WhatBecameOfAValueGivenUp::Owed => {
                values.reserved.push_front(given_up);
                Some(device)
            }
            WhatBecameOfAValueGivenUp::LostWithTheGpu => {
                values.reserved.clear();
                None
            }
        }
    }

    /// Signal `value` from the queue once the write signaling
    /// `latest_submitted` completed, or, where the queue refuses, from the CPU
    /// once that write has: a host signal must be below every signal pending
    /// on the queue, so none is made past one, on a lost GPU neither.
    fn signal_from_the_queue_or_else_the_cpu(
        &self,
        device: &HostVulkanDevice,
        value: u64,
        latest_submitted: Option<u64>,
    ) -> WhatBecameOfAValueGivenUp {
        let refusal = match self.signal_from_the_queue(device, value, latest_submitted) {
            Ok(submission) => return WhatBecameOfAValueGivenUp::SignaledByTheQueue(submission),
            Err(refusal) => refusal,
        };
        let no_signal_is_pending = latest_submitted
            .is_none_or(|latest_submitted| self.has_reached(latest_submitted).unwrap_or(false));
        if no_signal_is_pending
            && (self.has_reached(value).unwrap_or(false)
                || self.timeline.signal_host(value).is_ok())
        {
            return WhatBecameOfAValueGivenUp::SignaledByTheCpu;
        }
        if device_loss::the_gpu_is_lost() {
            tracing::error!(
                value,
                %refusal,
                "a surface's completion value whose write was never submitted is lost with the GPU"
            );
            WhatBecameOfAValueGivenUp::LostWithTheGpu
        } else {
            tracing::debug!(
                value,
                %refusal,
                "a surface's completion value whose write was never submitted is owed"
            );
            WhatBecameOfAValueGivenUp::Owed
        }
    }

    fn signal_from_the_queue(
        &self,
        device: &HostVulkanDevice,
        value: u64,
        latest_submitted: Option<u64>,
    ) -> Result<HostVulkanQueueSubmissionsSnapshot> {
        #[cfg(all(test, target_os = "linux"))]
        use std::sync::atomic::Ordering;
        #[cfg(all(test, target_os = "linux"))]
        if self
            .signals_with_no_write_still_to_refuse
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .is_ok()
        {
            return Err(Error::GpuError(
                "a test refused a signal with no write".into(),
            ));
        }
        device.submit_a_timeline_signal_with_no_work(&self.timeline, value, latest_submitted)
    }

    /// Have the submission of the latest signal with no write named as one the
    /// queue is never done with, though its value is signaled.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn have_the_queue_never_done_with_its_latest_signal_with_no_write(&self) {
        if let Some(signal) = &mut self.values.lock().latest_signal_with_no_write {
            signal.submission = signal.submission.naming_a_later_submission_on_each_queue();
        }
    }
}

impl OwesATimelineSignal for SurfaceCompletionTimeline {
    fn signal_what_it_owes(&self) -> WhetherToAskForWhatIsOwedAgain {
        let mut values = self.values.lock();
        let is_still_owed = self.signal_what_was_given_up(&mut values).is_some();
        // Held until the queue is done with its signal too, or the last
        // holder's drop would block whoever has what is owed signaled.
        let its_signal_is_running = values
            .latest_signal_with_no_write
            .as_ref()
            .is_some_and(|signal| !signal.the_queue_is_done().unwrap_or(true));
        values.its_device_holds_it = is_still_owed || its_signal_is_running;
        let ask_again = if values.its_device_holds_it {
            WhetherToAskForWhatIsOwedAgain::AskAgain
        } else {
            WhetherToAskForWhatIsOwedAgain::Done
        };
        drop(values);
        self.fewer_values_are_reserved.notify_all();
        ask_again
    }
}

/// A value reserved on a surface's completion timeline, which a reader may be
/// told of before the write signaling it is submitted.
///
/// Dropped before that write is submitted, it is given up: the queue signals
/// it with no write, so whoever was told of it goes on. Dropped after, it
/// does nothing. It takes the timeline's lock, so it is never dropped while
/// this thread holds the timeline through
/// [`hold_readers_back_while_submitting`](super::hold_readers_back_while_submitting).
#[must_use = "a reserved value let go of is signaled with no write"]
pub(crate) struct SurfaceCompletionReserved(SurfaceCompletionSignaled);

impl SurfaceCompletionReserved {
    /// The value reserved, and the timeline it is signaled on. A copy outlives
    /// the reservation, and is refused at a submission once it is given up.
    pub(crate) fn signaled(&self) -> &SurfaceCompletionSignaled {
        &self.0
    }
}

impl Drop for SurfaceCompletionReserved {
    fn drop(&mut self) {
        self.0.completion_timeline.give_up(self.0.value);
    }
}
