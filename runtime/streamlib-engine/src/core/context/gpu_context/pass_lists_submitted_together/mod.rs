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

use super::*;

use std::time::Instant;

use super::batch_descriptor_sets::{
    LatestSubmissionPerBatchDescriptorSet, WhatABatchWaitsFor, writes_reserved_besides_on_one_of,
};
use super::pass_list_planned::{PassListPlan, PassListRefusedAsItsImagesStood, PlannedPassList};
use super::pass_list_submission::{
    PassListSubmitted, SlotsOfTheRingsLookedOver, completion_timelines_touched_by,
    the_timelines_signaled,
};
use super::pass_lists_in_flight::{PassListInFlight, SurfacesAPassListWrites};
use super::pass_lowering::LoweredPassNamed;
use super::render_graph_compile::{
    ReadsAndWritesOfAGraph, RenderGraphCompilesKept, RenderGraphOfOneCompile, order_of_the_lists,
    order_of_the_lists_with_those_run_after,
};
use super::render_graph_of_the_lowered_passes::StatesTheListsBeforeLeave;
use super::values_reserved_by_a_pass_list::{
    AnsweredOnceItsValuesAreReserved, PassListToBeSubmitted, ReservedAheadOfALoneSubmission,
    ValuesReservedByAPassList,
};
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    SurfaceCompletionSignaled, hold_readers_back_while_submitting,
};
use crate::vulkan::rhi::{
    ARecordingSubmittedWithOthers, RhiCommandRecorder, submit_each_recording_with_the_others,
};
use completion_values_of_each_list::{
    give_up_each_value_a_list_left_would_signal_out_of_turn,
    take_the_completion_values_of_each_list,
};

/// One pass list of a compile, prepared on its own tick's thread to be
/// submitted with the rest, from
/// [`GpuContext::prepare_the_lowered_passes_answered_once_reserved`]. Dropped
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
    /// The values its submission signals, together with the rest or on its
    /// own; one it never makes gives them up.
    values_reserved: ValuesReservedByAPassList,
}

/// What preparing a pass list made of it.
enum HowAPassListWasPrepared {
    /// A list of no passes, which submits nothing.
    OfNothing,
    Refused(Error),
    Recorded(Box<PassListRecorded>),
    /// To be planned again, as [`PassListRefusedAsItsImagesStood`] says.
    RefusedAsItsImagesStood(Box<PassListToPlanAgain>),
    /// A slot of a kernel's descriptor ring it records through was reserved
    /// by another list, or a write is reserved on a surface it reads or
    /// writes, or it runs after such a list, or it submits under another
    /// context's lock: it is planned again, recorded and submitted once the
    /// rest are. It holds the plan it found its slot or its surface reserved
    /// with, which tells the lists that run after it; `None` where no list is held
    /// back for it any more: the order is taken, or it submits under another
    /// context's lock.
    LeftUntilTheRestAreSubmitted(Option<Box<PassListPlan>>),
}

/// What a pass list to be submitted with others is submitted through.
struct WhatAPassListSubmitsThrough {
    recorder: RhiCommandRecorder,
    slots: Vec<Option<u32>>,
    /// Each descriptor-ring slot it holds reserved, by its kernel's key,
    /// until it is submitted through it or lets go of it.
    reserved: Vec<(usize, usize)>,
    /// The value the submission signals on the completion timeline of each
    /// surface it writes, once taken at the submit.
    writes: Option<SurfacesAPassListWrites>,
}

/// A pass list recorded through the descriptor-ring slots it reserved, its
/// recording ended, not yet submitted.
struct PassListRecorded {
    through: WhatAPassListSubmitsThrough,
    planned: PlannedPassList,
    /// The place among the list's timed passes of the pass each GPU timestamp
    /// mark of the recording follows.
    timed_passes_in_the_order_marked: Vec<usize>,
}

/// A pass list refused as its images stood while it was prepared, holding
/// what it is recorded through where it is planned again and runs.
struct PassListToPlanAgain {
    through: WhatAPassListSubmitsThrough,
    refused: PassListRefusedAsItsImagesStood,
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

    /// What the list reads and writes, where it is recorded, to be planned
    /// again, or left with a plan.
    fn reads_and_writes(&self) -> Option<(&RenderGraphOfOneCompile, &ReadsAndWritesOfAGraph)> {
        match &self.prepared {
            HowAPassListWasPrepared::Recorded(recorded) => {
                Some(recorded.planned.reads_and_writes())
            }
            HowAPassListWasPrepared::RefusedAsItsImagesStood(to_plan_again) => {
                Some(to_plan_again.refused.reads_and_writes())
            }
            HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(plan) => {
                plan.as_deref().map(PassListPlan::reads_and_writes)
            }
            HowAPassListWasPrepared::OfNothing | HowAPassListWasPrepared::Refused(_) => None,
        }
    }

    /// What the list is submitted through, where it is recorded or to be
    /// planned again, with its passes and the values it reserved.
    fn passes_and_what_they_submit_through(
        &mut self,
    ) -> Option<(
        &[LoweredPassNamed],
        &ValuesReservedByAPassList,
        &mut WhatAPassListSubmitsThrough,
    )> {
        let through = match &mut self.prepared {
            HowAPassListWasPrepared::Recorded(recorded) => &mut recorded.through,
            HowAPassListWasPrepared::RefusedAsItsImagesStood(to_plan_again) => {
                &mut to_plan_again.through
            }
            HowAPassListWasPrepared::OfNothing
            | HowAPassListWasPrepared::Refused(_)
            | HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(_) => return None,
        };
        Some((&self.passes, &self.values_reserved, through))
    }

    /// Whether the list is submitted on its own once the rest are.
    fn is_left_until_the_rest_are_submitted(&self) -> bool {
        matches!(
            self.prepared,
            HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(_)
        )
    }

    /// Whether the list was refused, or holds nothing to submit.
    fn submits_nothing(&self) -> bool {
        matches!(
            self.prepared,
            HowAPassListWasPrepared::OfNothing | HowAPassListWasPrepared::Refused(_)
        )
    }

    /// Take what the list is submitted through and its plan, where it is
    /// recorded or to be planned again, leaving it a list of nothing for the
    /// caller to answer for. A list left to be submitted on its own, of
    /// nothing, or already refused keeps its own answer: `None`.
    fn give_up_its_place_in_the_submission(
        &mut self,
    ) -> Option<(WhatAPassListSubmitsThrough, PassListPlan)> {
        match std::mem::replace(&mut self.prepared, HowAPassListWasPrepared::OfNothing) {
            HowAPassListWasPrepared::Recorded(recorded) => {
                let PassListRecorded {
                    through, planned, ..
                } = *recorded;
                Some((through, PassListPlan::Planned(planned)))
            }
            HowAPassListWasPrepared::RefusedAsItsImagesStood(to_plan_again) => {
                let PassListToPlanAgain { through, refused } = *to_plan_again;
                Some((through, PassListPlan::RefusedAsItsImagesStood(refused)))
            }
            its_own_answer => {
                self.prepared = its_own_answer;
                None
            }
        }
    }

    /// Take the list to be planned again where it is one, leaving it a list
    /// of nothing for the caller to answer for.
    fn take_what_is_to_plan_again(&mut self) -> Option<PassListToPlanAgain> {
        match std::mem::replace(&mut self.prepared, HowAPassListWasPrepared::OfNothing) {
            HowAPassListWasPrepared::RefusedAsItsImagesStood(to_plan_again) => Some(*to_plan_again),
            its_own_answer => {
                self.prepared = its_own_answer;
                None
            }
        }
    }

    /// Let go of the reservation of each slot of `through` under the lock of
    /// the context the list was prepared on, and hand its recorder back to
    /// that context's pool.
    fn let_go_of(&self, through: WhatAPassListSubmitsThrough) {
        self.prepared_on
            .let_go_of_the_reservations(&through.reserved);
        self.prepared_on
            .hand_a_pass_list_recorder_that_submitted_nothing_back(through.recorder);
    }

    /// [`Self::let_go_of`] with that lock held, as `latest_submissions`.
    fn let_go_under_the_lock_of(
        &self,
        latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
        through: WhatAPassListSubmitsThrough,
    ) {
        latest_submissions.let_go_of_the_reservations_of(&through.reserved);
        self.prepared_on
            .hand_a_pass_list_recorder_that_submitted_nothing_back(through.recorder);
    }

    /// Refuse the list with `refusal` where it was to be submitted with the
    /// rest, letting go of what it was to be submitted through under
    /// `latest_submissions`, the lock of the context it was prepared on, and
    /// giving up the values it reserved, which a list after it may signal past.
    fn refuse_where_it_was_to_submit(
        &mut self,
        latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
        refusal: Error,
    ) {
        let Some((through, _)) = self.give_up_its_place_in_the_submission() else {
            return;
        };
        self.prepared = HowAPassListWasPrepared::Refused(refusal);
        self.values_reserved.give_up();
        self.let_go_under_the_lock_of(latest_submissions, through);
    }

    /// Leave the list, where it was to be submitted with the rest, to be
    /// recorded and submitted on its own once they are, letting go of what it
    /// was to be submitted through under `latest_submissions`, the lock of the
    /// context it was prepared on.
    fn leave_until_the_rest_are_submitted(
        &mut self,
        latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
    ) {
        if let Some((through, _)) = self.give_up_its_place_in_the_submission() {
            self.prepared = HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(None);
            self.let_go_under_the_lock_of(latest_submissions, through);
        }
    }

    /// [`Self::leave_until_the_rest_are_submitted`] where a write is reserved
    /// on a surface the list reads or writes, keeping its plan for the lists
    /// that run after it. Submitted on its own, it has that write submitted
    /// first and waits for it holding no slot the write may need. A
    /// write `reserved_by_the_compile` is not waited for: the thread that
    /// would wait is the one that submits it.
    fn leave_it_behind_a_reserved_write(
        &mut self,
        latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
        reserved_by_the_compile: &[SurfaceCompletionSignaled],
    ) {
        if writes_reserved_besides_on_one_of(
            reserved_by_the_compile,
            completion_timelines_touched_by(&self.passes),
        )
        .is_none()
        {
            return;
        }
        if let Some((through, plan)) = self.give_up_its_place_in_the_submission() {
            self.prepared =
                HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(Some(Box::new(plan)));
            self.let_go_under_the_lock_of(latest_submissions, through);
        }
    }

    /// Leave the list out of a submission made under another context's lock,
    /// and out of its order: it is submitted on its own once the rest are, or
    /// keeps the refusal it was prepared with.
    fn leave_to_the_context_it_was_prepared_on(&mut self) {
        let (through, plan) = if let HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(plan) =
            &mut self.prepared
        {
            (None, plan.take().map(|plan| *plan))
        } else {
            self.give_up_its_place_in_the_submission().unzip()
        };
        if let Some(plan) = plan {
            self.prepared = match plan {
                PassListPlan::Planned(_) => {
                    HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(None)
                }
                PassListPlan::RefusedAsItsImagesStood(refused) => {
                    HowAPassListWasPrepared::Refused(refused.refusal)
                }
            };
        }
        if let Some(through) = through {
            self.let_go_of(through);
        }
    }

    /// The list submitted with the others, as its preparation left it: in
    /// flight from `submitting` where it was recorded and submitted, a list
    /// of nothing, refused, or recorded and submitted now on its own, past
    /// what is `reserved_by_the_compile`.
    fn answered(
        mut self,
        submitting: Instant,
        reserved_by_the_compile: &[SurfaceCompletionSignaled],
    ) -> PassListSubmittedWithOthers {
        let passes = std::mem::take(&mut self.passes);
        let prepared = std::mem::replace(&mut self.prepared, HowAPassListWasPrepared::OfNothing);
        let in_flight = match prepared {
            HowAPassListWasPrepared::OfNothing => {
                Ok(self
                    .prepared_on
                    .pass_list_in_flight(&passes, self.started, None))
            }
            HowAPassListWasPrepared::Refused(refusal) => Err(refusal),
            HowAPassListWasPrepared::RefusedAsItsImagesStood(to_plan_again) => {
                self.let_go_of(to_plan_again.through);
                Err(to_plan_again.refused.refusal)
            }
            HowAPassListWasPrepared::Recorded(recorded) => {
                let PassListRecorded {
                    mut through,
                    timed_passes_in_the_order_marked,
                    ..
                } = *recorded;
                match through.writes.take() {
                    Some(writes) => Ok(self.prepared_on.pass_list_in_flight(
                        &passes,
                        self.started,
                        Some((
                            through.recorder,
                            PassListSubmitted {
                                submitting,
                                writes,
                                timed_passes_in_the_order_marked,
                            },
                        )),
                    )),
                    None => {
                        self.let_go_of(through);
                        Err(Error::GpuError(
                            "a pass list recorded to submit with others was never submitted".into(),
                        ))
                    }
                }
            }
            HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(_) => self
                .prepared_on
                .submit_the_lowered_passes_past_what_is_reserved(
                    &passes,
                    self.compiles_kept.as_ref(),
                    ReservedAheadOfALoneSubmission {
                        by_its_compile: reserved_by_the_compile,
                        by_itself: Some(&self.values_reserved),
                    },
                ),
        };
        PassListSubmittedWithOthers { passes, in_flight }
    }
}

impl Drop for PassListPrepared {
    fn drop(&mut self) {
        if let Some((through, _)) = self.give_up_its_place_in_the_submission() {
            self.let_go_of(through);
        }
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
    /// [`Self::prepare_the_lowered_passes_answered_once_reserved`], with
    /// nothing to answer.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn prepare_the_lowered_passes_to_submit_with_others(
        &self,
        passes: Vec<LoweredPassNamed>,
        compiles_kept: Option<&RenderGraphCompilesKept>,
    ) -> PassListPrepared {
        self.prepare_the_lowered_passes_answered_once_reserved(passes, compiles_kept, None)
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
    /// `compiles_kept`.
    ///
    /// `answered` runs between the reservation of the list's slots and its
    /// recording where the value of each surface it writes is reserved then:
    /// not for a list left until the rest are submitted, one to be planned
    /// again, or one a value can't be reserved for, which takes its values as
    /// it is submitted.
    pub(crate) fn prepare_the_lowered_passes_answered_once_reserved(
        &self,
        passes: Vec<LoweredPassNamed>,
        compiles_kept: Option<&RenderGraphCompilesKept>,
        answered: Option<AnsweredOnceItsValuesAreReserved<'_>>,
    ) -> PassListPrepared {
        self.let_go_of_pass_list_holds_whose_submission_completed();
        let started = Instant::now();
        let (prepared, values_reserved) = if passes.is_empty() {
            (
                HowAPassListWasPrepared::OfNothing,
                ValuesReservedByAPassList::default(),
            )
        } else {
            match self.record_the_passes_outside_the_lock(&passes, compiles_kept, answered) {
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
            prepared,
            values_reserved,
        }
    }

    /// Reserve the slots `passes` record through and record them through
    /// those slots with the lock let go; left until the rest are submitted
    /// where a slot it needs is reserved by another list. Passes refused as
    /// their images stand hold their slots, unrecorded, and keep that refusal
    /// where no slot comes free in time. The values `answered` names are
    /// reserved under the lock the slots are, and answered once it is let go.
    fn record_the_passes_outside_the_lock(
        &self,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
        answered: Option<AnsweredOnceItsValuesAreReserved<'_>>,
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
                        SlotsOfTheRingsLookedOver::InUse(WhatABatchWaitsFor::AReservedSet) => {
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
            locked.reserve(*descriptor_set);
        }
        let values_reserved_and_the_answer = match (&plan, answered) {
            (PassListPlan::Planned(planned), Some(answered)) => {
                ValuesReservedByAPassList::of_the_passes(
                    &mut locked,
                    passes,
                    &self.device.inner,
                    &answered.submits_its_writes,
                )
                .map(|values_reserved| (planned, values_reserved, answered.answer))
            }
            _ => None,
        };
        drop(locked);
        let values_reserved = match values_reserved_and_the_answer {
            Some((planned, values_reserved, answer)) => {
                answer(&PassListToBeSubmitted {
                    planned,
                    values_reserved: &values_reserved,
                });
                values_reserved
            }
            None => ValuesReservedByAPassList::default(),
        };
        let prepared = self
            .an_idle_pass_list_recorder_for(passes)
            .and_then(|recorder| {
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
    /// note in `latest_submissions` what they record through. Refused, none
    /// is submitted.
    fn submit_the_recorded_lists(
        &self,
        latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
        lists: &mut [PassListPrepared],
    ) -> Result<()> {
        let every_completion_signaled = every_completion_signaled(lists);
        let completions_being_submitted =
            hold_readers_back_while_submitting(&every_completion_signaled)?;
        let Some(submitted) = self.submit_each_recorded_list_at_once(lists) else {
            return Ok(());
        };
        let submission = submitted?;
        #[cfg(all(test, target_os = "linux"))]
        if let Some(run_once_submitted) = self.pass_list_submitted_hook.lock().take() {
            run_once_submitted();
        }
        for (passes, recorded) in lists
            .iter_mut()
            .filter_map(PassListPrepared::passes_and_the_list_recorded)
        {
            self.count_a_pass_list_submitted(passes);
            for descriptor_set in std::mem::take(&mut recorded.through.reserved) {
                latest_submissions.note_a_submission_through(descriptor_set, submission);
            }
        }
        completions_being_submitted.note_they_were_submitted_once(|| {
            for list in lists.iter() {
                if let Some(recorded) = list.recorded() {
                    recorded.planned.publish_the_states_it_leaves();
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
    order_of_the_lists_with_those_run_after(&touched, &left)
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
