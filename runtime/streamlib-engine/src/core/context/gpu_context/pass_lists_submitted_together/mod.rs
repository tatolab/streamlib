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
//! found, is recorded again first, under the lock, and one refused as its
//! images stood is planned again there. A list that found a slot it needs
//! reserved by another list, or a write reserved on a surface it reads or
//! writes, is recorded and submitted once the rest are, on its own, and so is
//! each list that runs after it. A list may reserve the value of each surface
//! it writes before it is recorded, for its tick to be answered naming them.

mod completion_values_of_each_list;
mod pass_list_prepared;

use super::*;

use crate::core::performance_recording::GraphicsWorkToCount;
use crate::core::performance_recording::RunGraphicsWorkIsFor;
use crate::vulkan::rhi::the_one_run_this_thread_submits_for;

use std::sync::Weak;
use std::time::Instant;

use super::batch_descriptor_sets::{LatestSubmissionPerBatchDescriptorSet, WhatABatchWaitsFor};
use super::pass_list_planned::{PassListPlan, PlannedPassList};
use super::pass_list_submission::{
    SlotsOfTheRingsLookedOver, hold_rewrites_of_tensors_back,
    surface_ids_naming_a_tensor_being_rewritten_among_those_bound_by,
    tensors_another_process_may_import_bound_by, the_timelines_signaled,
};
use super::pass_lists_in_flight::PassListInFlight;
use super::pass_lowering::LoweredPassNamed;
use super::render_graph_compile::{
    RenderGraphCompilesKept, order_of_the_lists, order_of_the_lists_with_those_run_after,
};
use super::render_graph_of_the_lowered_passes::StatesTheListsBeforeLeave;
use super::values_reserved_by_a_pass_list::{
    AnswersOnceItsValuesAreReserved, PassListToBeSubmitted, ValuesReservedByAPassList,
};
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    HasAReservedWriteSubmitted, SurfaceCompletionSignaled, hold_readers_back_while_submitting,
};
use crate::vulkan::rhi::{
    ARecordingSubmittedWithOthers, RhiCommandRecorder, submit_each_recording_with_the_others,
};
use completion_values_of_each_list::{
    give_up_each_value_a_list_left_would_signal_out_of_turn,
    lists_signaling_past_a_value_another_reserved, take_the_completion_values_of_each_list,
};
pub(crate) use pass_list_prepared::PassListPrepared;
use pass_list_prepared::{
    HowAPassListWasPrepared, PassListRecorded, PassListToPlanAgain, WhatAPassListSubmitsThrough,
};

/// One pass list of a compile once submitted with the rest: its passes, and
/// the list in flight or what refused it.
pub(crate) struct PassListSubmittedWithOthers {
    pub(crate) passes: Vec<LoweredPassNamed>,
    pub(crate) in_flight: Result<PassListInFlight>,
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

/// A list no one but the test submits, whoever asks.
#[cfg(test)]
pub(super) enum SubmittedByTheTest {}

#[cfg(test)]
impl HasAReservedWriteSubmitted for SubmittedByTheTest {
    fn have_the_reserved_write_submitted_now(&self) {
        match *self {}
    }
}

impl GpuContext {
    /// [`Self::prepare_the_lowered_passes_answered_once_reserved`], with
    /// nothing to answer.
    #[cfg(test)]
    pub(crate) fn prepare_the_lowered_passes_to_submit_with_others(
        &self,
        passes: Vec<LoweredPassNamed>,
        compiles_kept: Option<&RenderGraphCompilesKept>,
    ) -> PassListPrepared {
        self.prepare_the_lowered_passes_answered_once_reserved(
            passes,
            compiles_kept,
            &(Weak::<SubmittedByTheTest>::new() as Weak<dyn HasAReservedWriteSubmitted>),
            None,
        )
    }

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
    /// `compiles_kept`. `submits_its_compile` has it submitted where something
    /// outside its compile waits for a slot or a value it reserved.
    ///
    /// `answers` runs between the reservation of the list's slots and its
    /// recording where the value of each surface it writes is reserved then:
    /// not for a list left until the rest are submitted, one to be planned
    /// again, or one a value can't be reserved for, which takes its values as
    /// it is submitted.
    pub(crate) fn prepare_the_lowered_passes_answered_once_reserved(
        &self,
        passes: Vec<LoweredPassNamed>,
        compiles_kept: Option<&RenderGraphCompilesKept>,
        submits_its_compile: &Weak<dyn HasAReservedWriteSubmitted>,
        answers: Option<AnswersOnceItsValuesAreReserved<'_>>,
    ) -> PassListPrepared {
        self.let_go_of_pass_list_holds_whose_submission_completed();
        let started = Instant::now();
        let made_for = the_one_run_this_thread_submits_for();
        let (prepared, values_reserved) = if passes.is_empty() {
            (
                HowAPassListWasPrepared::OfNothing,
                ValuesReservedByAPassList::default(),
            )
        } else {
            match self.record_the_passes_outside_the_lock(
                &passes,
                compiles_kept,
                submits_its_compile,
                answers,
                made_for
                    .as_ref()
                    .map(RunGraphicsWorkIsFor::graphics_work)
                    .unwrap_or_default(),
            ) {
                Ok(prepared) => prepared,
                Err(refusal) => (
                    HowAPassListWasPrepared::Refused(refusal),
                    ValuesReservedByAPassList::default(),
                ),
            }
        };
        PassListPrepared {
            prepared_on: self.clone(),
            passes,
            compiles_kept: compiles_kept.cloned(),
            started,
            submitted_for: made_for.map(RunGraphicsWorkIsFor::about_to_submit),
            prepared,
            values_reserved,
        }
    }

    /// Reserve the slots `passes` record through and record them through
    /// those slots with the lock let go; left until the rest are submitted
    /// where a slot it needs is reserved by another list. Passes refused as
    /// their images stand hold their slots, unrecorded, and keep that refusal
    /// where no slot comes free in time. Where `answers` is to run, the values
    /// are reserved under the lock the slots are, and it runs once that is let
    /// go. The recording counts `graphics_work` of each pass.
    fn record_the_passes_outside_the_lock(
        &self,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
        submits_its_compile: &Weak<dyn HasAReservedWriteSubmitted>,
        answers: Option<AnswersOnceItsValuesAreReserved<'_>>,
        graphics_work: GraphicsWorkToCount,
    ) -> Result<(HowAPassListWasPrepared, ValuesReservedByAPassList)> {
        Self::refuse_a_kernel_run_past_its_ring(passes)?;
        let plan = self.plan_the_passes_to_submit_with_others(passes, compiles_kept)?;
        let looked_for_slots = self.lock_once_the_batch_may_be_submitted(
            &self.latest_submission_per_kernel_descriptor_set,
            "a pass list of a compile waiting for a free slot of a kernel it runs",
            |latest_submissions| {
                Ok(
                    match self.free_slot_for_each_pass(latest_submissions, passes)? {
                        SlotsOfTheRingsLookedOver::Free(slots) => Ok(Some(slots)),
                        SlotsOfTheRingsLookedOver::InUse(WhatABatchWaitsFor::AReservedSet(_)) => {
                            Ok(None)
                        }
                        SlotsOfTheRingsLookedOver::InUse(running) => Err(running),
                    },
                )
            },
        );
        let (mut locked, slots) = match looked_for_slots {
            Ok(found) => found,
            Err(no_slot) => {
                return Err(match plan {
                    PassListPlan::Planned(_) => no_slot,
                    PassListPlan::RefusedAsItsImagesStood(refused) => refused.refusal,
                });
            }
        };
        let Some(slots) = slots else {
            return Ok((
                HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(Some(Box::new(plan))),
                ValuesReservedByAPassList::default(),
            ));
        };
        let reserved = descriptor_sets_recorded_through(passes, &slots);
        for descriptor_set in &reserved {
            locked.reserve(*descriptor_set, Weak::clone(submits_its_compile));
        }
        let values_reserved_and_the_answer = match (&plan, answers) {
            (PassListPlan::Planned(planned), Some(answers)) => {
                ValuesReservedByAPassList::of_the_passes(
                    &mut locked,
                    passes,
                    &self.device.inner,
                    submits_its_compile,
                )
                .map(|values_reserved| (planned, values_reserved, answers))
            }
            _ => None,
        };
        drop(locked);
        let values_reserved = match values_reserved_and_the_answer {
            Some((planned, mut values_reserved, answers)) => {
                let where_never_submitted = answers(&PassListToBeSubmitted {
                    planned,
                    values_reserved: &values_reserved,
                });
                values_reserved.run_where_never_submitted(where_never_submitted);
                values_reserved
            }
            None => ValuesReservedByAPassList::default(),
        };
        let recorder = self.an_idle_pass_list_recorder_for(passes, graphics_work);
        #[cfg(all(test, target_os = "linux"))]
        let recorder = self.refused_where_a_test_refuses_the_recording(recorder);
        let prepared = recorder.and_then(|recorder| {
            let mut through = WhatAPassListSubmitsThrough {
                recorder,
                slots,
                reserved: reserved.clone(),
                writes: None,
            };
            match plan {
                PassListPlan::Planned(planned) => {
                    match record_to_submit_with_others(
                        &mut through.recorder,
                        passes,
                        &through.slots,
                        &planned,
                    ) {
                        Ok(timed_passes_in_the_order_marked) => Ok(
                            HowAPassListWasPrepared::Recorded(Box::new(PassListRecorded {
                                through,
                                planned,
                                timed_passes_in_the_order_marked,
                                tensors_being_rewritten: Vec::new(),
                            })),
                        ),
                        Err(refusal) => {
                            self.hand_a_pass_list_recorder_that_submitted_nothing_back(
                                through.recorder,
                            );
                            Err(refusal)
                        }
                    }
                }
                PassListPlan::RefusedAsItsImagesStood(refused) => {
                    Ok(HowAPassListWasPrepared::RefusedAsItsImagesStood(Box::new(
                        PassListToPlanAgain { through, refused },
                    )))
                }
            }
        });
        if prepared.is_err() {
            self.let_go_of_the_reservations(&reserved);
        }
        prepared.map(|prepared| (prepared, values_reserved))
    }

    /// Let go of the reservation of each of `reserved`, for a list never
    /// submitted.
    fn let_go_of_the_reservations(&self, reserved: &[(usize, usize)]) {
        self.latest_submission_per_kernel_descriptor_set
            .lock()
            .let_go_of_the_reservations_of(reserved);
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
    /// order. A list whose barriers no longer hold is recorded again first, and
    /// one refused as its images stood planned again. A submission the queue
    /// refuses refuses every list in it.
    ///
    /// A list that found a slot reserved, or reads or writes a surface a write
    /// outside this compile is reserved on, is planned again and submitted on
    /// its own once the rest are, and so is each list that runs after it in
    /// the order, one after another in that order. One prepared on a context
    /// submitting under another lock is submitted on its own too, in no order
    /// with the rest: one of them reading what it writes reads what was there
    /// before.
    ///
    /// A list signals the values it reserved, and never waits for one
    /// another list here reserved: this thread is the one to submit it.
    pub(crate) fn submit_the_pass_lists_prepared_together(
        &self,
        mut lists: Vec<PassListPrepared>,
    ) -> Vec<PassListSubmittedWithOthers> {
        for list in &mut lists {
            if !self.submits_under_the_lock_of(&list.prepared_on) {
                list.leave_to_the_context_it_was_prepared_on();
            }
        }
        let reserved_by_the_compile: Vec<SurfaceCompletionSignaled> = lists
            .iter()
            .flat_map(|list| list.values_reserved.signaled().cloned())
            .collect();
        // Held from the look at what is reserved until the submission. A pass
        // list reserves its values under it too, so none is reserved between
        // the two.
        let mut locked = self.latest_submission_per_kernel_descriptor_set.lock();
        for list in &mut lists {
            list.leave_it_behind_a_reserved_write(&mut locked, &reserved_by_the_compile);
        }
        let (order, run_after_one_left) = the_order_to_submit_in(&lists);
        for place in run_after_one_left {
            lists[place].leave_until_the_rest_are_submitted(&mut locked);
        }
        let runs_as_given = order.is_sorted();
        if !runs_as_given {
            lists = in_the_order(lists, &order);
        }
        give_up_each_value_a_list_left_would_signal_out_of_turn(&mut lists);
        take_the_completion_values_of_each_list(&mut locked, &mut lists);
        self.record_again_each_list_whose_barriers_no_longer_hold(&mut locked, &mut lists);
        let submitting = Instant::now();
        if let Err(refusal) = self.submit_the_recorded_lists(&mut locked, &mut lists) {
            let refusal = refusal.to_string();
            for list in &mut lists {
                list.refuse_where_it_was_to_submit(&mut locked, Error::GpuError(refusal.clone()));
            }
        }
        drop(locked);
        self.latest_submission_per_kernel_descriptor_set
            .tell_a_reservation_was_let_go();
        let answered = lists
            .into_iter()
            .map(|list| list.answered(submitting, &reserved_by_the_compile));
        if runs_as_given {
            return answered.collect();
        }
        let mut answered: Vec<_> = order.into_iter().zip(answered).collect();
        answered.sort_unstable_by_key(|(place, _)| *place);
        answered.into_iter().map(|(_, list)| list).collect()
    }

    /// Submit every recorded list of `lists` at once, holding each reader of
    /// what they write back until their values and layouts are recorded, and
    /// each helper's rewrite of a tensor they bind until they are noted on
    /// it, and note in `latest_submissions` what they record through. Refused,
    /// none is submitted.
    fn submit_the_recorded_lists(
        &self,
        latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
        lists: &mut [PassListPrepared],
    ) -> Result<()> {
        let every_completion_signaled = every_completion_signaled(lists);
        let completions_being_submitted =
            hold_readers_back_while_submitting(&every_completion_signaled)?;
        let tensors: Vec<_> = lists
            .iter()
            .filter(|list| list.recorded().is_some())
            .flat_map(|list| tensors_another_process_may_import_bound_by(&list.passes))
            .cloned()
            .collect();
        let rewrites_held_back = hold_rewrites_of_tensors_back(&tensors);
        let Some(submitted) = self.submit_each_recorded_list_at_once(lists) else {
            return Ok(());
        };
        let submission = submitted?;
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
            for descriptor_set in std::mem::take(&mut recorded.through.reserved) {
                latest_submissions.note_a_submission_through(descriptor_set, submission);
            }
        }
        completions_being_submitted.note_they_were_submitted_once(|| {
            for list in lists.iter() {
                if let Some(recorded) = list.recorded() {
                    recorded.planned.publish_the_states_it_leaves(&submission);
                }
            }
        });
        Ok(())
    }

    /// Record again, under the lock every pass list submits under, each
    /// recorded list of `lists` whose barriers no longer hold from the state
    /// the lists before it leave its images in, and plan and record from it
    /// each one refused as its images stood; one refused then is refused.
    fn record_again_each_list_whose_barriers_no_longer_hold(
        &self,
        latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
        lists: &mut [PassListPrepared],
    ) {
        let mut states_the_lists_before_leave: StatesTheListsBeforeLeave = HashMap::new();
        for list in lists.iter_mut() {
            self.record_a_list_refused_as_its_images_stood(
                latest_submissions,
                list,
                &states_the_lists_before_leave,
            );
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
                        &mut recorded.through.recorder,
                        passes,
                        &recorded.through.slots,
                        &recorded.planned,
                    )?;
                    Ok(())
                });
            if let Err(refusal) = settled {
                list.refuse_where_it_was_to_submit(latest_submissions, refusal);
                continue;
            }
            recorded
                .planned
                .note_the_states_it_leaves(&mut states_the_lists_before_leave);
        }
    }

    /// Plan `list` again, where it was refused as its images stood, from the
    /// states the lists before it leave them in, and record it; one refused
    /// then too is refused, letting go in `latest_submissions` of what it
    /// reserved.
    fn record_a_list_refused_as_its_images_stood(
        &self,
        latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
        list: &mut PassListPrepared,
        states_the_lists_before_leave: &StatesTheListsBeforeLeave,
    ) {
        let Some(PassListToPlanAgain {
            mut through,
            refused,
        }) = list.take_what_is_to_plan_again()
        else {
            return;
        };
        let recorded = self
            .plan_again_what_was_refused(
                refused,
                &list.passes,
                list.compiles_kept.as_ref(),
                states_the_lists_before_leave,
            )
            .and_then(|planned| {
                let timed_in_the_order_marked = record_to_submit_with_others(
                    &mut through.recorder,
                    &list.passes,
                    &through.slots,
                    &planned,
                )?;
                Ok((planned, timed_in_the_order_marked))
            });
        list.prepared = match recorded {
            Ok((planned, timed_passes_in_the_order_marked)) => {
                HowAPassListWasPrepared::Recorded(Box::new(PassListRecorded {
                    through,
                    planned,
                    timed_passes_in_the_order_marked,
                    tensors_being_rewritten: Vec::new(),
                }))
            }
            Err(refusal) => {
                list.let_go_under_the_lock_of(latest_submissions, through);
                HowAPassListWasPrepared::Refused(refusal)
            }
        };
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
                    recorder: &mut recorded.through.recorder,
                    wait: held_back.as_ref()?.wait(),
                    signals: the_timelines_signaled(
                        &recorded.through.writes.as_ref()?.completions_signaled,
                    ),
                })
            })
            .collect();
        if recordings.is_empty() {
            return None;
        }
        #[cfg(all(test, target_os = "linux"))]
        if self
            .the_next_submission_of_lists_together_is_refused
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Some(Err(Error::GpuError(
                "a test refused the submission of the lists of a compile".into(),
            )));
        }
        Some(submit_each_recording_with_the_others(&mut recordings))
    }

    /// Refuse the next submission of the pass lists of a compile together, as
    /// a queue refusing it would, before anything of it is submitted.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn refuse_the_next_submission_of_lists_together(&self) {
        self.the_next_submission_of_lists_together_is_refused
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Refuse the next recording of a pass list of a compile, before anything
    /// of it is recorded.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn refuse_the_next_recording_of_a_list_of_a_compile(&self) {
        self.the_next_recording_of_a_list_of_a_compile_is_refused
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(all(test, target_os = "linux"))]
    fn refused_where_a_test_refuses_the_recording(
        &self,
        recorder: Result<RhiCommandRecorder>,
    ) -> Result<RhiCommandRecorder> {
        if !self
            .the_next_recording_of_a_list_of_a_compile_is_refused
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return recorder;
        }
        self.hand_a_pass_list_recorder_that_submitted_nothing_back(recorder?);
        Err(Error::GpuError(
            "a test refused the recording of a list of a compile".into(),
        ))
    }
}

/// The places of `lists` in the order to submit them in, by what each reads
/// and writes, with the places of those that run after one left until the
/// rest are submitted.
fn the_order_to_submit_in(lists: &[PassListPrepared]) -> (Vec<usize>, Vec<usize>) {
    let touched: Vec<_> = lists
        .iter()
        .map(PassListPrepared::reads_and_writes)
        .collect();
    let left: Vec<usize> = lists
        .iter()
        .enumerate()
        .filter(|(_, list)| {
            matches!(
                list.prepared,
                HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(Some(_))
            )
        })
        .map(|(place, _)| place)
        .collect();
    if left.is_empty() {
        return (order_of_the_lists(&touched), Vec::new());
    }
    order_of_the_lists_with_those_run_after(
        &touched,
        &left,
        &lists_signaling_past_a_value_another_reserved(lists),
    )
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

/// Every value the recorded lists of `lists` signal on the completion
/// timelines of what they write.
fn every_completion_signaled(lists: &[PassListPrepared]) -> Vec<SurfaceCompletionSignaled> {
    lists
        .iter()
        .filter_map(|list| list.recorded()?.through.writes.as_ref())
        .flat_map(|writes| writes.completions_signaled.iter().cloned())
        .collect()
}
