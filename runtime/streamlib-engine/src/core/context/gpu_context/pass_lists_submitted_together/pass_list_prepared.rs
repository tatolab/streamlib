// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One pass list of a compile between its preparation and its answer: what
//! preparing it made of it, what it is submitted through and holds reserved,
//! and how it leaves the submission of the rest.

use super::*;

use crate::core::performance_recording::SubmissionForARecordedRun;

use super::super::batch_descriptor_sets::writes_reserved_besides_on_one_of;
use super::super::pass_list_planned::PassListRefusedAsItsImagesStood;
use super::super::pass_list_submission::{PassListSubmitted, completion_timelines_touched_by};
use super::super::pass_lists_in_flight::SurfacesAPassListWrites;
use super::super::render_graph_compile::{ReadsAndWritesOfAGraph, RenderGraphOfOneCompile};
use super::super::values_reserved_by_a_pass_list::ReservedAheadOfALoneSubmission;

/// One pass list of a compile, prepared on its own tick's thread to be
/// submitted with the rest, from
/// [`GpuContext::prepare_the_lowered_passes_answered_once_reserved`]. Dropped
/// before its submission answered it, it lets go of what it reserved.
pub(crate) struct PassListPrepared {
    /// The context the list was prepared on, whose lock its reservations are
    /// held under and whose pool its recorder came from.
    pub(super) prepared_on: GpuContext,
    pub(super) passes: Vec<LoweredPassNamed>,
    /// The compiles the list's program keeps; `None` for a list run once.
    pub(super) compiles_kept: Option<RenderGraphCompilesKept>,
    pub(super) started: Instant,
    /// The submission the list is to be, for its run, in a project that is recorded.
    pub(super) recorded_for: Option<SubmissionForARecordedRun>,
    pub(super) prepared: HowAPassListWasPrepared,
    /// The values its submission signals, together with the rest or on its
    /// own; one it never makes gives them up.
    pub(super) values_reserved: ValuesReservedByAPassList,
}

/// What preparing a pass list made of it.
pub(super) enum HowAPassListWasPrepared {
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
    /// with, which tells the lists that run after it; `None` where no list is
    /// held back for it any more: the order is taken, or it submits under
    /// another context's lock.
    LeftUntilTheRestAreSubmitted(Option<Box<PassListPlan>>),
}

/// What a pass list to be submitted with others is submitted through.
pub(super) struct WhatAPassListSubmitsThrough {
    pub(super) recorder: RhiCommandRecorder,
    pub(super) slots: Vec<Option<u32>>,
    /// Each descriptor-ring slot it holds reserved, by its kernel's key,
    /// until it is submitted through it or lets go of it.
    pub(super) reserved: Vec<(usize, usize)>,
    /// The value the submission signals on the completion timeline of each
    /// surface it writes, once taken at the submit.
    pub(super) writes: Option<SurfacesAPassListWrites>,
}

/// A pass list recorded through the descriptor-ring slots it reserved, its
/// recording ended, not yet submitted.
pub(super) struct PassListRecorded {
    pub(super) through: WhatAPassListSubmitsThrough,
    pub(super) planned: PlannedPassList,
    /// The place among the list's timed passes of the pass each GPU timestamp
    /// mark of the recording follows.
    pub(super) timed_passes_in_the_order_marked: Vec<usize>,
    /// Surface ids of the bound tensors a helper was rewriting when the list
    /// was submitted; none before.
    pub(super) tensors_being_rewritten: Vec<Arc<str>>,
}

/// A pass list refused as its images stood while it was prepared, holding
/// what it is recorded through where it is planned again and runs.
pub(super) struct PassListToPlanAgain {
    pub(super) through: WhatAPassListSubmitsThrough,
    pub(super) refused: PassListRefusedAsItsImagesStood,
}

impl PassListPrepared {
    /// The list once recorded, where it is.
    pub(super) fn recorded(&self) -> Option<&PassListRecorded> {
        match &self.prepared {
            HowAPassListWasPrepared::Recorded(recorded) => Some(recorded),
            _ => None,
        }
    }

    /// The list once recorded, where it is, with its passes.
    pub(super) fn passes_and_the_list_recorded(
        &mut self,
    ) -> Option<(&[LoweredPassNamed], &mut PassListRecorded)> {
        match &mut self.prepared {
            HowAPassListWasPrepared::Recorded(recorded) => Some((&self.passes, recorded)),
            _ => None,
        }
    }

    /// What the list reads and writes, where it is recorded, to be planned
    /// again, or left with a plan.
    pub(super) fn reads_and_writes(
        &self,
    ) -> Option<(&RenderGraphOfOneCompile, &ReadsAndWritesOfAGraph)> {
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
    pub(super) fn passes_and_what_they_submit_through(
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
    pub(super) fn is_left_until_the_rest_are_submitted(&self) -> bool {
        matches!(
            self.prepared,
            HowAPassListWasPrepared::LeftUntilTheRestAreSubmitted(_)
        )
    }

    /// Whether the list was refused, or holds nothing to submit.
    pub(super) fn submits_nothing(&self) -> bool {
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
    pub(super) fn take_what_is_to_plan_again(&mut self) -> Option<PassListToPlanAgain> {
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
    pub(super) fn let_go_under_the_lock_of(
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
    pub(super) fn refuse_where_it_was_to_submit(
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
    pub(super) fn leave_until_the_rest_are_submitted(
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
    pub(super) fn leave_it_behind_a_reserved_write(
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
    pub(super) fn leave_to_the_context_it_was_prepared_on(&mut self) {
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
    pub(super) fn answered(
        mut self,
        submitting: Instant,
        reserved_by_the_compile: &[SurfaceCompletionSignaled],
    ) -> PassListSubmittedWithOthers {
        let passes = std::mem::take(&mut self.passes);
        let recorded_for = self.recorded_for.take();
        let prepared = std::mem::replace(&mut self.prepared, HowAPassListWasPrepared::OfNothing);
        let in_flight = match prepared {
            HowAPassListWasPrepared::OfNothing => {
                Ok(self
                    .prepared_on
                    .pass_list_in_flight(&passes, self.started, None, None))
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
                    tensors_being_rewritten,
                    ..
                } = *recorded;
                match through.writes.take() {
                    Some(writes) => Ok(self.prepared_on.pass_list_in_flight(
                        &passes,
                        self.started,
                        recorded_for,
                        Some((
                            through.recorder,
                            PassListSubmitted {
                                submitting,
                                writes,
                                timed_passes_in_the_order_marked,
                                tensors_being_rewritten,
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
                    recorded_for,
                    ReservedAheadOfALoneSubmission {
                        by_its_compile: reserved_by_the_compile,
                        by_itself: Some(&self.values_reserved),
                    },
                ),
        };
        if in_flight.is_ok() {
            self.values_reserved.note_the_list_is_submitted();
        }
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
