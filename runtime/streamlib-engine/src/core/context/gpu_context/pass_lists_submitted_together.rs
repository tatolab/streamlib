// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pass lists of one compile, submitted together.
//!
//! Each list is recorded on its own tick's thread, all of them at once,
//! outside the lock every pass list submits under: it reserves the slots of
//! its kernels' descriptor rings under the lock, records through them with
//! the lock let go, and ends its recording. The lists are then submitted
//! together under the lock in one batch of one queue submission, in the order
//! [`order_of_the_lists`] gives them. A list whose recorded barriers no longer
//! hold, once a list before it or a submission since has touched an image it
//! found, is recorded again first, under the lock. A list that found a slot it
//! needs reserved by another list is recorded and submitted once the rest are,
//! on its own.

use super::*;

use std::time::Instant;

use super::batch_descriptor_sets::{LatestSubmissionPerBatchDescriptorSet, WhatABatchWaitsFor};
use super::pass_list_planned::PlannedPassList;
use super::pass_list_submission::{
    PassListSubmitted, SlotsOfTheRingsLookedOver, hold_rewrites_of_tensors_back,
    surface_ids_naming_a_tensor_being_rewritten_among_those_bound_by,
    tensors_another_process_may_import_bound_by, the_timelines_signaled,
};
use super::pass_lists_in_flight::{PassListInFlight, SurfacesAPassListWrites};
use super::pass_lowering::LoweredPassNamed;
use super::render_graph_compile::{RenderGraphCompilesKept, order_of_the_lists};
use super::render_graph_of_the_lowered_passes::StatesTheListsBeforeLeave;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    SurfaceCompletionSignaled, hold_readers_back_while_submitting,
};
use crate::vulkan::rhi::{
    ARecordingSubmittedWithOthers, RhiCommandRecorder, each_timeline_once_at_its_highest_value,
    submit_each_recording_with_the_others,
};

/// One pass list of a compile, prepared on its own tick's thread to be
/// submitted with the rest, from
/// [`GpuContext::prepare_the_lowered_passes_to_submit_with_others`]. Dropped
/// before its submission answered it, it lets go of what it reserved.
pub(crate) struct PassListPrepared {
    /// The context the list was prepared on, whose lock its reservations are
    /// held under and whose pool its recorder came from.
    prepared_on: GpuContext,
    passes: Vec<LoweredPassNamed>,
    /// The compiles the list's program keeps; `None` for a list run once.
    compiles_kept: Option<RenderGraphCompilesKept>,
    started: Instant,
    prepared: HowAPassListWasPrepared,
}

/// What preparing a pass list made of it.
enum HowAPassListWasPrepared {
    /// A list of no passes, which submits nothing.
    OfNothing,
    Refused(Error),
    Recorded(Box<PassListRecorded>),
    /// A slot of a kernel's descriptor ring it records through was reserved
    /// by another list: it is recorded and submitted once the rest are.
    LeftUntilTheRestAreSubmitted,
}

/// A pass list recorded through the descriptor-ring slots it reserved, its
/// recording ended, not yet submitted.
struct PassListRecorded {
    recorder: RhiCommandRecorder,
    slots: Vec<Option<u32>>,
    /// Each descriptor-ring slot it holds reserved, by its kernel's key,
    /// until it is submitted through it or lets go of it.
    reserved: Vec<(usize, usize)>,
    planned: PlannedPassList,
    /// The place among the list's timed passes of the pass each GPU timestamp
    /// mark of the recording follows.
    timed_passes_in_the_order_marked: Vec<usize>,
    /// The value the submission signals on the completion timeline of each
    /// surface it writes, once taken at the submit.
    writes: Option<SurfacesAPassListWrites>,
    /// Surface ids of the bound tensors a helper was rewriting when the list
    /// was submitted; none before.
    tensors_being_rewritten: Vec<Arc<str>>,
}

/// One pass list of a compile once submitted with the rest: its passes, and
/// the list in flight or what refused it.
pub(crate) struct PassListSubmittedWithOthers {
    pub(crate) passes: Vec<LoweredPassNamed>,
    pub(crate) in_flight: Result<PassListInFlight>,
}

impl PassListPrepared {
    /// The list once recorded, where it is.
    fn recorded(&self) -> Option<&PassListRecorded> {
        match &self.prepared {
            HowAPassListWasPrepared::Recorded(recorded) => Some(recorded),
            _ => None,
        }
    }

    /// The list once recorded, where it is, with its passes.
    fn passes_and_the_list_recorded(
        &mut self,
    ) -> Option<(&[LoweredPassNamed], &mut PassListRecorded)> {
        match &mut self.prepared {
            HowAPassListWasPrepared::Recorded(recorded) => Some((&self.passes, recorded)),
            _ => None,
        }
    }

    /// Refuse the list with `refusal` where it is recorded: the reservation
    /// of each slot it records through is let go of in `latest_submissions`,
    /// the lock of the context it was prepared on, and its recorder goes back
    /// to that context's pool.
    fn refuse_once_recorded(
        &mut self,
        latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
        refusal: Error,
    ) {
        // A list left to be submitted on its own, of nothing, or already
        // refused keeps its own answer.
        if !matches!(self.prepared, HowAPassListWasPrepared::Recorded(_)) {
            return;
        }
        let HowAPassListWasPrepared::Recorded(recorded) = std::mem::replace(
            &mut self.prepared,
            HowAPassListWasPrepared::Refused(refusal),
        ) else {
            return;
        };
        for descriptor_set in recorded.reserved {
            latest_submissions.let_go_of_the_reservation_of(descriptor_set);
        }
        self.prepared_on
            .hand_a_pass_list_recorder_that_submitted_nothing_back(recorded.recorder);
    }

    /// Leave the list, where it is recorded, to be recorded and submitted on
    /// its own once the rest are: what it reserved is let go of, and its
    /// recorder goes back to the pool of the context it was prepared on.
    fn leave_until_the_rest_are_submitted(&mut self) {
        // A list of nothing or already refused keeps its own answer.
        if !matches!(self.prepared, HowAPassListWasPrepared::Recorded(_)) {
            return;
        }
        let HowAPassListWasPrepared::Recorded(recorded) = std::mem::replace(
            &mut self.prepared,
            HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted,
        ) else {
            return;
        };
        self.prepared_on
            .let_go_of_the_reservations(&recorded.reserved);
        self.prepared_on
            .hand_a_pass_list_recorder_that_submitted_nothing_back(recorded.recorder);
    }

    /// The list submitted with the others, as its preparation left it: in
    /// flight from `submitting` where it was recorded and submitted, a list
    /// of nothing, refused, or recorded and submitted now on its own.
    fn answered(mut self, submitting: Instant) -> PassListSubmittedWithOthers {
        let passes = std::mem::take(&mut self.passes);
        let prepared = std::mem::replace(&mut self.prepared, HowAPassListWasPrepared::OfNothing);
        let in_flight = match prepared {
            HowAPassListWasPrepared::OfNothing => {
                Ok(self
                    .prepared_on
                    .pass_list_in_flight(&passes, self.started, None))
            }
            HowAPassListWasPrepared::Refused(refusal) => Err(refusal),
            HowAPassListWasPrepared::Recorded(recorded) => {
                let PassListRecorded {
                    recorder,
                    reserved,
                    timed_passes_in_the_order_marked,
                    writes,
                    tensors_being_rewritten,
                    ..
                } = *recorded;
                match writes {
                    Some(writes) => Ok(self.prepared_on.pass_list_in_flight(
                        &passes,
                        self.started,
                        Some((
                            recorder,
                            PassListSubmitted {
                                submitting,
                                writes,
                                timed_passes_in_the_order_marked,
                                tensors_being_rewritten,
                            },
                        )),
                    )),
                    None => {
                        self.prepared_on.let_go_of_the_reservations(&reserved);
                        self.prepared_on
                            .hand_a_pass_list_recorder_that_submitted_nothing_back(recorder);
                        Err(Error::GpuError(
                            "a pass list recorded to submit with others was never submitted".into(),
                        ))
                    }
                }
            }
            HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted => self
                .prepared_on
                .submit_the_lowered_passes(&passes, self.compiles_kept.as_ref()),
        };
        PassListSubmittedWithOthers { passes, in_flight }
    }
}

impl Drop for PassListPrepared {
    fn drop(&mut self) {
        self.leave_until_the_rest_are_submitted();
    }
}

/// Each descriptor-ring slot `passes` record through, by its kernel's key,
/// where `slots` names the slot of each pass.
fn descriptor_sets_recorded_through(
    passes: &[LoweredPassNamed],
    slots: &[Option<u32>],
) -> Vec<(usize, usize)> {
    passes
        .iter()
        .zip(slots)
        .filter_map(|(named, slot)| {
            let (kernel_key, _) = named.pass.kernel_and_its_ring()?;
            Some((kernel_key, (*slot)? as usize))
        })
        .collect()
}

/// Begin `recorder`, record `passes` as `planned` through `slots`, and end the
/// recording to submit with others; a refused recording is abandoned. Answers
/// the place among the timed passes of the one each GPU timestamp mark follows.
fn record_to_submit_with_others(
    recorder: &mut RhiCommandRecorder,
    passes: &[LoweredPassNamed],
    slots: &[Option<u32>],
    planned: &PlannedPassList,
) -> Result<Vec<usize>> {
    recorder.begin()?;
    planned
        .record(recorder, passes, slots)
        .and_then(|timed_in_the_order_marked| {
            recorder.end_to_submit_with_others()?;
            Ok(timed_in_the_order_marked)
        })
        .inspect_err(|_| recorder.abort_recording())
}

impl GpuContext {
    /// Prepare `passes` to be submitted with the other pass lists of their
    /// compile through [`Self::submit_the_pass_lists_prepared_together`]:
    /// reserve a slot of its kernel's descriptor ring for each raster and
    /// compute pass under the lock every pass list submits under, waiting
    /// with the lock let go for a running submission to free one, then
    /// record the passes through them with the lock let go and end the
    /// recording. A list that finds a slot it needs reserved by another list
    /// waits for nothing: it is recorded once the rest are submitted. Lets go
    /// first of every earlier list's holds whose submission has completed. A
    /// list of a retained program is planned through the compiles it keeps,
    /// `compiles_kept`.
    pub(crate) fn prepare_the_lowered_passes_to_submit_with_others(
        &self,
        passes: Vec<LoweredPassNamed>,
        compiles_kept: Option<&RenderGraphCompilesKept>,
    ) -> PassListPrepared {
        self.let_go_of_pass_list_holds_whose_submission_completed();
        let started = Instant::now();
        let prepared = if passes.is_empty() {
            HowAPassListWasPrepared::OfNothing
        } else {
            match self.record_the_passes_outside_the_lock(&passes, compiles_kept) {
                Ok(Some(recorded)) => HowAPassListWasPrepared::Recorded(Box::new(recorded)),
                Ok(None) => HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted,
                Err(refusal) => HowAPassListWasPrepared::Refused(refusal),
            }
        };
        PassListPrepared {
            prepared_on: self.clone(),
            passes,
            compiles_kept: compiles_kept.cloned(),
            started,
            prepared,
        }
    }

    /// Reserve the slots `passes` record through and record them through
    /// those slots with the lock let go; `None` where a slot it needs is
    /// reserved by another list.
    fn record_the_passes_outside_the_lock(
        &self,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
    ) -> Result<Option<PassListRecorded>> {
        Self::refuse_a_kernel_run_past_its_ring(passes)?;
        let planned = self.plan_the_passes(passes, compiles_kept)?;
        let (mut locked, slots) = self.lock_once_the_batchs_descriptor_sets_are_free(
            &self.latest_submission_per_kernel_descriptor_set,
            "a pass list of a compile waiting for a free slot of a kernel it runs",
            |latest_submissions| {
                Ok(
                    match self.free_slot_for_each_pass(latest_submissions, passes)? {
                        SlotsOfTheRingsLookedOver::Free(slots) => Ok(Some(slots)),
                        SlotsOfTheRingsLookedOver::InUse(WhatABatchWaitsFor::AReservedSet) => {
                            Ok(None)
                        }
                        SlotsOfTheRingsLookedOver::InUse(running) => Err(running),
                    },
                )
            },
        )?;
        let Some(slots) = slots else {
            return Ok(None);
        };
        let reserved = descriptor_sets_recorded_through(passes, &slots);
        for descriptor_set in &reserved {
            locked.reserve(*descriptor_set);
        }
        drop(locked);
        let recorded = self
            .an_idle_pass_list_recorder_for(passes)
            .and_then(|mut recorder| {
                match record_to_submit_with_others(&mut recorder, passes, &slots, &planned) {
                    Ok(timed_passes_in_the_order_marked) => Ok(PassListRecorded {
                        recorder,
                        slots,
                        reserved: reserved.clone(),
                        planned,
                        timed_passes_in_the_order_marked,
                        writes: None,
                        tensors_being_rewritten: Vec::new(),
                    }),
                    Err(refusal) => {
                        self.hand_a_pass_list_recorder_that_submitted_nothing_back(recorder);
                        Err(refusal)
                    }
                }
            });
        if recorded.is_err() {
            self.let_go_of_the_reservations(&reserved);
        }
        recorded.map(Some)
    }

    /// Let go of the reservation of each of `reserved`, for a list never
    /// submitted.
    fn let_go_of_the_reservations(&self, reserved: &[(usize, usize)]) {
        let mut locked = self.latest_submission_per_kernel_descriptor_set.lock();
        for descriptor_set in reserved {
            locked.let_go_of_the_reservation_of(*descriptor_set);
        }
        drop(locked);
        self.latest_submission_per_kernel_descriptor_set
            .tell_a_reservation_was_let_go();
    }

    /// Whether `other` submits its pass lists under the lock this context
    /// submits its own under.
    fn submits_under_the_lock_of(&self, other: &GpuContext) -> bool {
        Arc::ptr_eq(
            &self.latest_submission_per_kernel_descriptor_set,
            &other.latest_submission_per_kernel_descriptor_set,
        )
    }

    /// Submit every list of `lists` in one batch of one queue submission,
    /// under the lock every pass list submits under, in the order
    /// [`order_of_the_lists`] gives them; answer each, in the order given.
    /// Each surface's completion value rises through the lists in their
    /// order. A list whose barriers no longer hold is recorded again first. A
    /// submission the queue refuses refuses every list in it.
    ///
    /// A list that found no free slot, or was prepared on a context
    /// submitting under another lock, is planned again and submitted on its
    /// own once the rest are. Its first plan is let go of with what it
    /// reserved, so it holds no list back: one of the rest reading what it
    /// writes reads what was there before, and it writes over what a list
    /// given after it wrote to the same surface.
    pub(crate) fn submit_the_pass_lists_prepared_together(
        &self,
        mut lists: Vec<PassListPrepared>,
    ) -> Vec<PassListSubmittedWithOthers> {
        for list in &mut lists {
            if !self.submits_under_the_lock_of(&list.prepared_on) {
                list.leave_until_the_rest_are_submitted();
            }
        }
        let order = the_order_to_submit_in(&lists);
        let runs_as_given = order.is_sorted();
        if !runs_as_given {
            lists = in_the_order(lists, &order);
        }
        let mut locked = self.latest_submission_per_kernel_descriptor_set.lock();
        take_the_completion_values_of_each_list(&mut locked, &mut lists);
        self.record_again_each_list_whose_barriers_no_longer_hold(&mut locked, &mut lists);
        let every_completion_signaled = each_completion_signaled_once(&lists);
        let submitting = Instant::now();
        let completions_being_submitted =
            hold_readers_back_while_submitting(&every_completion_signaled);
        let tensors: Vec<_> = lists
            .iter()
            .filter(|list| list.recorded().is_some())
            .flat_map(|list| tensors_another_process_may_import_bound_by(&list.passes))
            .cloned()
            .collect();
        let rewrites_held_back = hold_rewrites_of_tensors_back(&tensors);
        match self.submit_each_recorded_list_at_once(&mut lists) {
            Some(Ok(submission)) => {
                let rewrites_under_way =
                    self.note_the_tensors_bound_were_submitted(rewrites_held_back, submission);
                for (passes, recorded) in lists
                    .iter_mut()
                    .filter_map(PassListPrepared::passes_and_the_list_recorded)
                {
                    recorded.tensors_being_rewritten =
                        surface_ids_naming_a_tensor_being_rewritten_among_those_bound_by(
                            passes,
                            &rewrites_under_way,
                        );
                    self.count_a_pass_list_submitted(passes);
                    for descriptor_set in std::mem::take(&mut recorded.reserved) {
                        locked.note_a_submission_through(descriptor_set, submission);
                    }
                }
                completions_being_submitted.note_they_were_submitted_once(|| {
                    for list in &lists {
                        if let Some(recorded) = list.recorded() {
                            recorded.planned.publish_the_states_it_leaves();
                        }
                    }
                });
            }
            Some(Err(refusal)) => {
                drop(rewrites_held_back);
                drop(completions_being_submitted);
                let refusal = refusal.to_string();
                for list in &mut lists {
                    list.refuse_once_recorded(&mut locked, Error::GpuError(refusal.clone()));
                }
            }
            None => {
                drop(rewrites_held_back);
                drop(completions_being_submitted);
            }
        }
        drop(locked);
        self.latest_submission_per_kernel_descriptor_set
            .tell_a_reservation_was_let_go();
        let answered = lists.into_iter().map(|list| list.answered(submitting));
        if runs_as_given {
            return answered.collect();
        }
        let mut answered: Vec<_> = order.into_iter().zip(answered).collect();
        answered.sort_unstable_by_key(|(place, _)| *place);
        answered.into_iter().map(|(_, list)| list).collect()
    }

    /// Record again, under the lock every pass list submits under, each
    /// recorded list of `lists` whose barriers no longer hold from the state
    /// the lists before it leave its images in; one refused then is refused.
    fn record_again_each_list_whose_barriers_no_longer_hold(
        &self,
        latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
        lists: &mut [PassListPrepared],
    ) {
        let mut states_the_lists_before_leave: StatesTheListsBeforeLeave = HashMap::new();
        for list in lists.iter_mut() {
            let PassListPrepared {
                passes,
                compiles_kept,
                prepared: HowAPassListWasPrepared::Recorded(recorded),
                ..
            } = &mut *list
            else {
                continue;
            };
            let settled = self
                .bring_the_plan_up_to_date(
                    &mut recorded.planned,
                    passes,
                    compiles_kept.as_ref(),
                    &states_the_lists_before_leave,
                )
                .and_then(|still_holds| {
                    if still_holds {
                        return Ok(());
                    }
                    #[cfg(all(test, target_os = "linux"))]
                    self.pass_lists_recorded_again
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    recorded.timed_passes_in_the_order_marked = record_to_submit_with_others(
                        &mut recorded.recorder,
                        passes,
                        &recorded.slots,
                        &recorded.planned,
                    )?;
                    Ok(())
                });
            if let Err(refusal) = settled {
                list.refuse_once_recorded(latest_submissions, refusal);
                continue;
            }
            recorded
                .planned
                .note_the_states_it_leaves(&mut states_the_lists_before_leave);
        }
    }

    /// Hand every recorded list of `lists` to the queue in one submission, in
    /// their order, signaling the values they took; `None` where no list is
    /// recorded.
    fn submit_each_recorded_list_at_once(
        &self,
        lists: &mut [PassListPrepared],
    ) -> Option<Result<crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot>> {
        let held_back: Vec<_> = lists
            .iter()
            .map(|list| {
                list.recorded()
                    .map(|_| self.the_hold_a_pass_list_is_submitted_behind(&list.passes))
            })
            .collect();
        let mut recordings: Vec<ARecordingSubmittedWithOthers<'_>> = lists
            .iter_mut()
            .zip(&held_back)
            .filter_map(|(list, held_back)| {
                let (_, recorded) = list.passes_and_the_list_recorded()?;
                Some(ARecordingSubmittedWithOthers {
                    recorder: &mut recorded.recorder,
                    wait: held_back.as_ref()?.wait(),
                    signals: the_timelines_signaled(
                        &recorded.writes.as_ref()?.completions_signaled,
                    ),
                })
            })
            .collect();
        if recordings.is_empty() {
            return None;
        }
        Some(submit_each_recording_with_the_others(&mut recordings))
    }
}

/// The places of `lists` in the order to submit them in, by what the recorded
/// ones read and write.
fn the_order_to_submit_in(lists: &[PassListPrepared]) -> Vec<usize> {
    let touched: Vec<_> = lists
        .iter()
        .map(|list| {
            list.recorded()
                .map(|recorded| recorded.planned.reads_and_writes())
        })
        .collect();
    order_of_the_lists(&touched)
}

/// `lists`, the one at each place of `order` in turn, which names each once.
fn in_the_order(lists: Vec<PassListPrepared>, order: &[usize]) -> Vec<PassListPrepared> {
    debug_assert_eq!(lists.len(), order.len(), "an order names each list once");
    let mut lists: Vec<Option<PassListPrepared>> = lists.into_iter().map(Some).collect();
    order
        .iter()
        .filter_map(|place| lists[*place].take())
        .collect()
}

/// Take the value each recorded list of `lists` signals on the completion
/// timeline of each surface it writes, each value of one timeline past the
/// one a list before it in the submission takes; a list refused then is
/// refused, letting go in `latest_submissions` of what it reserved.
fn take_the_completion_values_of_each_list(
    latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
    lists: &mut [PassListPrepared],
) {
    let mut taken_by_the_lists_before: Vec<SurfaceCompletionSignaled> = Vec::new();
    for list in lists.iter_mut() {
        let Some((passes, recorded)) = list.passes_and_the_list_recorded() else {
            continue;
        };
        match SurfacesAPassListWrites::of_the_passes(passes) {
            Ok(mut writes) => {
                for signaled in &mut writes.completions_signaled {
                    take_a_value_past_the_lists_before(signaled, &mut taken_by_the_lists_before);
                }
                recorded.writes = Some(writes);
            }
            Err(refusal) => list.refuse_once_recorded(latest_submissions, refusal),
        }
    }
}

/// Take for `signaled` a value past the one a list before it took on its
/// timeline, where one did, noting the value taken in `taken_by_the_lists_before`.
fn take_a_value_past_the_lists_before(
    signaled: &mut SurfaceCompletionSignaled,
    taken_by_the_lists_before: &mut Vec<SurfaceCompletionSignaled>,
) {
    match taken_by_the_lists_before
        .iter_mut()
        .find(|taken| taken.is_on(&signaled.completion_timeline))
    {
        Some(taken) => {
            signaled.value = signaled.value.max(taken.value + 1);
            taken.value = signaled.value;
        }
        None => taken_by_the_lists_before.push(signaled.clone()),
    }
}

/// Each completion timeline the recorded lists of `lists` signal, once,
/// with the highest value any of them signals on it.
fn each_completion_signaled_once(lists: &[PassListPrepared]) -> Vec<SurfaceCompletionSignaled> {
    let signaled = lists
        .iter()
        .filter_map(|list| list.recorded()?.writes.as_ref())
        .flat_map(|writes| &writes.completions_signaled)
        .map(|signaled| (&signaled.completion_timeline, signaled.value));
    each_timeline_once_at_its_highest_value(signaled, |one, other| Arc::ptr_eq(one, other))
        .into_iter()
        .map(|(completion_timeline, value)| SurfaceCompletionSignaled {
            completion_timeline: Arc::clone(completion_timeline),
            value,
        })
        .collect()
}
