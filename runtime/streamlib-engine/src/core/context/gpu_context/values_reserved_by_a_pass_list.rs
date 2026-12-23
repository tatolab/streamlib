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

/// How the tick of a pass list is answered once the value of each surface the
/// list writes is reserved, before the list is recorded or submitted.
pub(crate) struct AnsweredOnceItsValuesAreReserved<'tick> {
    /// What has the list submitted where something outside its compile reads
    /// or writes a surface it reserved a value on.
    pub(crate) submits_its_writes: Weak<dyn HasAReservedWriteSubmitted>,
    /// Called at most once, on the tick's own thread and under no lock a
    /// submission is made under; never where a value could not be reserved.
    pub(crate) answer: &'tick mut dyn FnMut(&PassListToBeSubmitted<'_>),
}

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
pub(super) struct ValuesReservedByAPassList(Vec<SurfaceCompletionReserved>);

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
        let each_takes_a_reservation = writes.completions_signaled.iter().all(|signaled| {
            let completion_timeline = &signaled.completion_timeline;
            !completion_timeline.another_process_may_signal_it()
                && !completion_timeline.a_write_is_reserved()
        });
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
            .map(Self)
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
        self.0.iter().map(SurfaceCompletionReserved::signaled)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Give up each value reserved, signaled with no write once every value
    /// reserved before it is submitted. Never called while this thread holds
    /// the timelines of a submission being made.
    pub(super) fn give_up(&mut self) {
        self.0.clear();
    }

    /// Give up the value reserved on each of `completion_timelines`, as
    /// [`Self::give_up`] does, answering whether one was.
    pub(super) fn give_up_those_on(
        &mut self,
        completion_timelines: &[Arc<SurfaceCompletionTimeline>],
    ) -> bool {
        let reserved_before = self.0.len();
        self.0.retain(|reserved| {
            !completion_timelines
                .iter()
                .any(|completion_timeline| reserved.signaled().is_on(completion_timeline))
        });
        self.0.len() < reserved_before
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
