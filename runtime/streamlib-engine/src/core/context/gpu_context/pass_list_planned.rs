// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list planned before it is recorded: its render graph, compiled from
//! the state each of its images was in then, and compiled again where an
//! image is in another once it is recorded or submitted.

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

use super::pass_lowering::LoweredPassNamed;
use super::render_graph_compile::{
    CompileFound, CompiledRenderGraph, ReadsAndWritesOfAGraph, RenderGraphCompilesKept,
    RenderGraphOfOneCompile, SubresourceState, SubresourcesWritten, compile_the_render_graph,
    what_the_passes_read_and_write,
};
use super::render_graph_of_the_lowered_passes::{
    RenderGraphOfAPassList, StatesTheListsBeforeLeave,
};
use crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot;

/// How many render graphs a context compiled, refused ones among them, and
/// how many compiles it kept served again.
#[derive(Debug, Default)]
pub(super) struct RenderGraphCompilesCounted {
    pub(super) compiled: AtomicU64,
    pub(super) reused: AtomicU64,
}

/// A pass list's render graph, compiled.
pub(super) struct PlannedPassList {
    pub(super) graph: RenderGraphOfAPassList,
    /// From the states `graph` holds its images entering in.
    pub(super) compiled: Arc<CompiledRenderGraph>,
}

/// What planning a pass list to submit with others made of it.
pub(super) enum PassListPlan {
    Planned(PlannedPassList),
    RefusedAsItsImagesStood(PassListRefusedAsItsImagesStood),
}

/// A pass list refused for the state its images were in as it was planned, a
/// copy from an image nothing had written yet: a list submitted ahead of it
/// may write that image, so it is planned again once those lists are known.
pub(super) struct PassListRefusedAsItsImagesStood {
    graph: RenderGraphOfAPassList,
    reads_and_writes: ReadsAndWritesOfAGraph,
    pub(super) refusal: Error,
}

impl GpuContext {
    /// Plan `passes` as [`Self::plan_the_passes`] does, to submit with other
    /// lists; refused only where no state its images could be in lets it run.
    pub(super) fn plan_the_passes_to_submit_with_others(
        &self,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
    ) -> Result<PassListPlan> {
        let graph = RenderGraphOfAPassList::of_the_lowered_passes(passes)?;
        match self.compile_of_the_graph(&graph, passes, compiles_kept) {
            Ok(compiled) => Ok(PassListPlan::Planned(PlannedPassList { graph, compiled })),
            Err(refusal) => match what_the_passes_read_and_write(&graph.graph) {
                Ok(reads_and_writes) => Ok(PassListPlan::RefusedAsItsImagesStood(
                    PassListRefusedAsItsImagesStood {
                        graph,
                        reads_and_writes,
                        refusal,
                    },
                )),
                Err(_) => Err(refusal),
            },
        }
    }

    /// Plan `passes`, `refused` as its images stood, again from the state
    /// each is in now, read as [`Self::bring_the_plan_up_to_date`] reads it.
    pub(super) fn plan_again_what_was_refused(
        &self,
        refused: PassListRefusedAsItsImagesStood,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
        states_the_lists_before_leave: &StatesTheListsBeforeLeave,
    ) -> Result<PlannedPassList> {
        let PassListRefusedAsItsImagesStood {
            mut graph, refusal, ..
        } = refused;
        if !graph.read_the_state_each_image_enters_in(states_the_lists_before_leave) {
            return Err(refusal);
        }
        let compiled = self.compile_of_the_graph(&graph, passes, compiles_kept)?;
        Ok(PlannedPassList { graph, compiled })
    }

    /// Plan `passes`, each image entering as its registration reads now,
    /// through a compile `compiles_kept` holds where one of a graph alike is
    /// there.
    pub(super) fn plan_the_passes(
        &self,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
    ) -> Result<PlannedPassList> {
        let graph = RenderGraphOfAPassList::of_the_lowered_passes(passes)?;
        let compiled = self.compile_of_the_graph(&graph, passes, compiles_kept)?;
        Ok(PlannedPassList { graph, compiled })
    }

    /// Compile `graph`, the one of `passes`, as it stands, or find it in
    /// `compiles_kept`.
    fn compile_of_the_graph(
        &self,
        graph: &RenderGraphOfAPassList,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
    ) -> Result<Arc<CompiledRenderGraph>> {
        let found = match compiles_kept {
            Some(kept) => kept.compile_of(&graph.graph),
            None => compile_the_render_graph(&graph.graph).map(|compiled| CompileFound {
                compiled: Arc::new(compiled),
                was_kept: false,
            }),
        };
        let counted = &self.render_graph_compiles_counted;
        let counter = if found.as_ref().is_ok_and(|found| found.was_kept) {
            &counted.reused
        } else {
            &counted.compiled
        };
        counter.fetch_add(1, Ordering::Relaxed);
        found
            .map(|found| found.compiled)
            .map_err(|refused| graph.refusal_naming_its_pass_and_surface(passes, refused))
    }

    /// Bring `planned`, the plan of `passes`, up to date with the state each
    /// image is in now, the one `states_the_lists_before_leave` holds for it
    /// where it holds one, else as its registration reads, through
    /// `compiles_kept` as [`Self::plan_the_passes`] does, answering whether a
    /// recording made of it before still holds: whether it compiles
    /// from those states to the very commands recorded. The states it leaves
    /// are taken from that compile either way.
    pub(super) fn bring_the_plan_up_to_date(
        &self,
        planned: &mut PlannedPassList,
        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
        states_the_lists_before_leave: &StatesTheListsBeforeLeave,
    ) -> Result<bool> {
        if !planned
            .graph
            .read_the_state_each_image_enters_in(states_the_lists_before_leave)
        {
            return Ok(true);
        }
        let compiled = self.compile_of_the_graph(&planned.graph, passes, compiles_kept)?;
        let records_the_same = compiled.records_what(&planned.compiled);
        planned.compiled = compiled;
        Ok(records_the_same)
    }
}

impl PassListPlan {
    /// The list's graph, and what the passes of it that run read and write.
    pub(super) fn reads_and_writes(&self) -> (&RenderGraphOfOneCompile, &ReadsAndWritesOfAGraph) {
        match self {
            Self::Planned(planned) => planned.reads_and_writes(),
            Self::RefusedAsItsImagesStood(refused) => refused.reads_and_writes(),
        }
    }
}

impl PassListRefusedAsItsImagesStood {
    /// Its graph, and what the passes of it that would run read and write.
    pub(super) fn reads_and_writes(&self) -> (&RenderGraphOfOneCompile, &ReadsAndWritesOfAGraph) {
        (&self.graph.graph, &self.reads_and_writes)
    }
}

impl PlannedPassList {
    /// Its graph, and what the passes of it that run read and write.
    pub(super) fn reads_and_writes(&self) -> (&RenderGraphOfOneCompile, &ReadsAndWritesOfAGraph) {
        (&self.graph.graph, &self.compiled.reads_and_writes)
    }

    /// The layout the list leaves `registration`'s image in, as planned;
    /// `None` for an image it does not name.
    pub(super) fn layout_left(&self, registration: &TextureRegistration) -> Option<VulkanLayout> {
        self.graph
            .images_with_their_registrations()
            .find(|(_, _, registrations)| {
                registrations
                    .iter()
                    .any(|named| named.handle == registration.handle)
            })
            .map(|(place, _, _)| self.compiled.states_left[place].layout)
    }

    /// Note in `states_left` the state the list leaves each of its images in.
    pub(super) fn note_the_states_it_leaves(&self, states_left: &mut StatesTheListsBeforeLeave) {
        states_left.extend(
            self.graph
                .images_with_their_registrations()
                .map(|(place, key, _)| (key, self.state_left_in(place))),
        );
    }

    /// Publish the state the list, submitted as `submission`, leaves each of
    /// its images in on every registration naming it, and note the submission
    /// on the image.
    pub(super) fn publish_the_states_it_leaves(
        &self,
        submission: &HostVulkanQueueSubmissionsSnapshot,
    ) {
        for (place, _, registrations) in self.graph.images_with_their_registrations() {
            for registration in registrations {
                let (state, written) = self.state_left_in(place);
                registration.note_the_state_left(state, written);
                registration
                    .texture()
                    .vulkan_inner()
                    .pass_lists_using_it()
                    .note_a_submission_using_it(submission);
            }
        }
    }

    /// The state the list leaves the resource at `place` among its graph's
    /// in, with which of its levels and layers anything has written.
    fn state_left_in(&self, place: usize) -> (SubresourceState, SubresourcesWritten) {
        (
            self.compiled.states_left[place],
            self.compiled.written_after[place].clone(),
        )
    }
}
