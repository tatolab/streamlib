// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list planned before it is recorded: its render graph, compiled from
//! the state each of its images was in then, and compiled again where an
//! image is in another once it is recorded or submitted.

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

use super::pass_lowering::LoweredPassNamed;
use super::render_graph_compile::{
    CompileFound, CompiledRenderGraph, RenderGraphCompilesKept, compile_the_render_graph,
};
use super::render_graph_of_the_lowered_passes::{
    RenderGraphOfAPassList, StatesTheListsBeforeLeave,
};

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
    /// The compiles its program keeps; `None` for a list run once.
    compiles_kept: Option<RenderGraphCompilesKept>,
}

impl GpuContext {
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
        Ok(PlannedPassList {
            graph,
            compiled,
            compiles_kept: compiles_kept.cloned(),
        })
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
    /// where it holds one, else as its registration reads, answering
    /// whether a recording made of it before still holds: whether it compiles
    /// from those states to the very commands recorded. The states it leaves
    /// are taken from that compile either way.
    pub(super) fn bring_the_plan_up_to_date(
        &self,
        planned: &mut PlannedPassList,
        passes: &[LoweredPassNamed],
        states_the_lists_before_leave: &StatesTheListsBeforeLeave,
    ) -> Result<bool> {
        if !planned
            .graph
            .read_the_state_each_image_enters_in(states_the_lists_before_leave)
        {
            return Ok(true);
        }
        let compiled =
            self.compile_of_the_graph(&planned.graph, passes, planned.compiles_kept.as_ref())?;
        let records_the_same = compiled.records_what(&planned.compiled);
        planned.compiled = compiled;
        Ok(records_the_same)
    }
}

impl PlannedPassList {
    /// The place among those of `passes`, the list planned, timed on their
    /// own of the pass each GPU timestamp mark of a recording follows, in the
    /// order the marks are recorded.
    pub(super) fn timed_passes_in_the_order_marked(
        &self,
        passes: &[LoweredPassNamed],
    ) -> Vec<usize> {
        let mut timed_before = 0;
        let place_of_each: Vec<Option<usize>> = passes
            .iter()
            .filter(|named| named.pass.kind_to_the_graph().is_some())
            .map(|named| {
                named.pass.is_timed_on_its_own().then(|| {
                    timed_before += 1;
                    timed_before - 1
                })
            })
            .collect();
        self.compiled
            .order
            .iter()
            .filter_map(|pass| place_of_each[*pass])
            .collect()
    }

    /// Note in `states_left` the state the list leaves each of its images in.
    pub(super) fn note_the_states_it_leaves(&self, states_left: &mut StatesTheListsBeforeLeave) {
        states_left.extend(
            self.graph
                .images_with_their_registrations()
                .map(|(place, key, _)| (key, self.compiled.states_left[place])),
        );
    }

    /// Publish the state the list leaves each of its images in on every
    /// registration naming it.
    pub(super) fn publish_the_states_it_leaves(&self) {
        for (place, _, registrations) in self.graph.images_with_their_registrations() {
            for registration in registrations {
                registration.note_the_access_left(self.compiled.states_left[place].into());
            }
        }
    }
}
