// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The completion values a pass list of a compile reserves on what it writes,
//! so its tick is answered naming them ahead of its submission.

use std::sync::Weak;

use super::*;

use super::batch_descriptor_sets::LatestSubmissionPerBatchDescriptorSet;
use super::pass_list_planned::PlannedPassList;
use super::pass_lists_in_flight::SurfacesAPassListWrites;
use super::pass_lowering::LoweredPassNamed;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::{
    HasAReservedWriteSubmitted, SurfaceCompletionReserved, SurfaceCompletionSignaled,
    SurfaceCompletionTimeline,
};

/// Answers the tick of a pass list once the value of each surface the list
/// writes is reserved, before the list is recorded or submitted: called at most
/// once, on the tick's own thread and under no lock a submission is made under;
/// never where a value could not be reserved. Answers what runs where the list
/// is never submitted after it.
pub(crate) type AnswersOnceItsValuesAreReserved<'tick> =
    &'tick mut dyn FnMut(&PassListToBeSubmitted<'_>) -> Option<RunsWhereNeverSubmitted>;

/// What a tick answered ahead of its pass list's submission has run where
/// that submission never comes, on whichever thread finds it out, before the
/// values the list still holds are signaled with no write.
pub(crate) type RunsWhereNeverSubmitted = Box<dyn FnOnce() + Send>;

/// A pass list planned, its values reserved, and neither recorded nor
/// submitted yet.
pub(crate) struct PassListToBeSubmitted<'list> {
    pub(super) planned: &'list PlannedPassList,
    pub(super) values_reserved: &'list ValuesReservedByAPassList,
}

impl PassListToBeSubmitted<'_> {
    /// The value the list's submission will signal on `registration`'s
    /// completion timeline; `None` for a texture the list does not write, or
    /// one with no completion timeline.
    pub(crate) fn completion_value_reserved_for(
        &self,
        registration: &TextureRegistration,
    ) -> Option<u64> {
        self.values_reserved
            .value_on(registration.completion_timeline()?)
    }

    /// Whether the list's submission will signal a value it reserved on
    /// `buffer`'s completion timeline, which a rewrite of the buffer waits
    /// for; not for a buffer carrying none.
    pub(crate) fn a_value_is_reserved_on_the_storage_buffer(
        &self,
        buffer: &crate::core::rhi::Buffer,
    ) -> bool {
        buffer
            .completion_timeline()
            .is_some_and(|timeline| self.values_reserved.value_on(timeline).is_some())
    }

    /// The layout the list will leave `registration`'s image in; `None` for
    /// an image the list does not name.
    pub(crate) fn layout_left(&self, registration: &TextureRegistration) -> Option<VulkanLayout> {
        self.planned.layout_left(registration)
    }
}

/// The value a pass list reserved on the completion timeline of each surface
/// it writes; none for a list that takes its values as it is submitted.
/// Dropped before the list is submitted, each is signaled with no write.
#[derive(Default)]
pub(super) struct ValuesReservedByAPassList {
    reserved: Vec<SurfaceCompletionReserved>,
    where_never_submitted: Option<RunsWhereNeverSubmitted>,
}

impl ValuesReservedByAPassList {
    /// Reserve a value for each surface `passes` write, all or none: `None`
    /// where a reader of one learns when it is done only by the list's own
    /// wait, where a write is reserved on one already, or where one's
    /// timeline takes no reservation. Such a list takes its values as it is
    /// submitted, and its tick is answered then.
    ///
    /// Called with the lock every pass list submits under held, as
    /// `_submits_under`: a compile being submitted finds each value reserved
    /// before it took its own, or reserves nothing behind it.
    pub(super) fn of_the_passes(
        _submits_under: &mut LatestSubmissionPerBatchDescriptorSet,
        passes: &[LoweredPassNamed],
        device: &Arc<crate::vulkan::rhi::HostVulkanDevice>,
        submits_its_writes: &Weak<dyn HasAReservedWriteSubmitted>,
    ) -> Option<Self> {
        let writes = SurfacesAPassListWrites::of_the_passes(passes).ok()?;
        // Looked at before any is reserved: one given up again is signaled by
        // a submission of its own.
        let each_takes_a_reservation = writes
            .completions_signaled
            .iter()
            .all(|signaled| signaled.completion_timeline.takes_a_reservation());
        if !each_takes_a_reservation || !writes.its_readers_learn_when_it_is_done_without_its_wait()
        {
            return None;
        }
        writes
            .completions_signaled
            .iter()
            .map(|signaled| {
                signaled
                    .completion_timeline
                    .reserve_the_value_of_a_later_write(device, Weak::clone(submits_its_writes))
            })
            .collect::<Result<Vec<_>>>()
            .inspect_err(|refusal| {
                tracing::debug!(%refusal, "a pass list takes its values as it is submitted");
            })
            .ok()
            .map(|reserved| Self {
                reserved,
                where_never_submitted: None,
            })
    }

    /// Have `where_never_submitted` run once where the list is never
    /// submitted.
    pub(super) fn run_where_never_submitted(
        &mut self,
        where_never_submitted: Option<RunsWhereNeverSubmitted>,
    ) {
        self.where_never_submitted = where_never_submitted;
    }

    /// Note that the list is submitted: nothing runs for its never being.
    pub(super) fn note_the_list_is_submitted(&mut self) {
        self.where_never_submitted = None;
    }

    /// The value reserved on `completion_timeline`, where one is.
    pub(super) fn value_on(
        &self,
        completion_timeline: &Arc<SurfaceCompletionTimeline>,
    ) -> Option<u64> {
        self.signaled()
            .find(|signaled| signaled.is_on(completion_timeline))
            .map(|signaled| signaled.value)
    }

    /// Each value reserved, with its completion timeline.
    pub(super) fn signaled(&self) -> impl Iterator<Item = &SurfaceCompletionSignaled> {
        self.reserved
            .iter()
            .map(SurfaceCompletionReserved::signaled)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.reserved.is_empty()
    }

    /// Give up each value reserved, as the list is never submitted: signaled
    /// with no write once every value reserved before it is submitted, after
    /// what runs where the list is never submitted. Never called while this
    /// thread holds the timelines of a submission being made.
    pub(super) fn give_up(&mut self) {
        if let Some(run) = self.where_never_submitted.take() {
            run();
        }
        self.reserved.clear();
    }

    /// Give up the value reserved on each of `completion_timelines`, for a
    /// list submitted later than the value allows, answering whether one was.
    pub(super) fn give_up_those_on(
        &mut self,
        completion_timelines: &[Arc<SurfaceCompletionTimeline>],
    ) -> bool {
        let reserved_before = self.reserved.len();
        self.reserved.retain(|reserved| {
            !completion_timelines
                .iter()
                .any(|completion_timeline| reserved.signaled().is_on(completion_timeline))
        });
        self.reserved.len() < reserved_before
    }
}

impl Drop for ValuesReservedByAPassList {
    fn drop(&mut self) {
        self.give_up();
    }
}

/// What was reserved ahead of a pass list submitted on its own: nothing, for
/// one of no compile.
#[derive(Clone, Copy, Default)]
pub(super) struct ReservedAheadOfALoneSubmission<'compile> {
    /// Every value the lists of its compile reserved, which it never waits
    /// for: the thread submitting it is the one that submits them.
    pub(super) by_its_compile: &'compile [SurfaceCompletionSignaled],
    /// Those of them the list reserved itself, which its submission signals.
    pub(super) by_itself: Option<&'compile ValuesReservedByAPassList>,
}
