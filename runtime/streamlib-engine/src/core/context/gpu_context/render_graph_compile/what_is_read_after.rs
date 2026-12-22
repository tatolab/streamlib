// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What reads each subresource after a place in the graph, found by walking
//! the passes backwards from its end.

use super::kept_for_each_subresource::{KeptForEachSubresource, Reached};
use super::what_a_pass_needs::NeedsOfAPass;
use super::{AfterTheGraph, GraphAccess, RenderGraphOfOneCompile};

/// What reads what a subresource holds, the least of it first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ReadAfter {
    ByNothing,
    /// Perhaps by later work, which only the pass that wrote it can say.
    PerhapsOnceTheGraphIsDone,
    /// By a later pass, or by the readers the graph leaves it for.
    ByAKnownReader,
}

/// What reads each subresource after the place the walk stands at.
pub(super) struct WhatIsReadAfter<'graph> {
    graph: &'graph RenderGraphOfOneCompile,
    /// By the resource's place among the graph's.
    of_each_resource: Vec<KeptForEachSubresource<ReadAfter>>,
}

impl<'graph> WhatIsReadAfter<'graph> {
    /// What reads each subresource after every pass of `graph`.
    pub(super) fn the_graph(graph: &'graph RenderGraphOfOneCompile) -> Self {
        Self {
            graph,
            of_each_resource: graph
                .resources
                .iter()
                .map(|resource| {
                    KeptForEachSubresource::AlikeThroughout(match resource.after_the_graph {
                        AfterTheGraph::HeldForThePassesAlone => ReadAfter::ByNothing,
                        AfterTheGraph::KeptAsLeft => ReadAfter::PerhapsOnceTheGraphIsDone,
                        AfterTheGraph::LeftForLaterReaders
                        | AfterTheGraph::LeftInTheLayoutItEnteredIn => ReadAfter::ByAKnownReader,
                    })
                })
                .collect(),
        }
    }

    /// The most that reads any subresource `access` names.
    pub(super) fn what(&self, access: &GraphAccess) -> ReadAfter {
        let resource = &self.graph.resources[access.resource];
        let read_after = &self.of_each_resource[access.resource];
        if access.covers_the_whole_of(resource) {
            return most_of(read_after.each());
        }
        access
            .subresources_of(resource)
            .map(|subresource| {
                most_of(read_after.over(resource, Reached::OneSubresource(subresource)))
            })
            .max()
            .unwrap_or(ReadAfter::ByNothing)
    }

    /// Whether the pass needing `needs` writes only what is held for the
    /// passes alone, and nothing reads any of it; never for a pass that writes
    /// nothing the graph names.
    fn nothing_reads_what_it_writes(&self, needs: &NeedsOfAPass) -> bool {
        let mut writes = needs
            .each()
            .filter(|(.., scope)| scope.writes_anything())
            .peekable();
        writes.peek().is_some()
            && writes.all(|(resource, reached, _)| {
                let written = &self.graph.resources[resource];
                written.after_the_graph == AfterTheGraph::HeldForThePassesAlone
                    && most_of(self.of_each_resource[resource].over(written, reached))
                        == ReadAfter::ByNothing
            })
    }

    /// Stand before the pass needing `needs`, the walk until now after it.
    pub(super) fn step_back_over(&mut self, needs: &NeedsOfAPass) {
        for (resource, reached, scope) in needs.each() {
            let read_after = if !scope.reads.is_nothing() {
                ReadAfter::ByAKnownReader
            } else if scope.discards {
                ReadAfter::ByNothing
            } else {
                continue;
            };
            self.of_each_resource[resource].change_over(
                &self.graph.resources[resource],
                reached,
                |_, kept| *kept = read_after,
            );
        }
    }
}

fn most_of(read_after: &[ReadAfter]) -> ReadAfter {
    read_after
        .iter()
        .copied()
        .max()
        .unwrap_or(ReadAfter::ByNothing)
}

/// The passes of `order`, in it, but for each that writes only what is held
/// for the passes alone and no pass left after it reads.
pub(super) fn passes_whose_writes_are_read(
    graph: &RenderGraphOfOneCompile,
    needs_of_each_pass: &[NeedsOfAPass],
    order: &[usize],
) -> Vec<usize> {
    let mut read_after = WhatIsReadAfter::the_graph(graph);
    let mut run_last_first = Vec::with_capacity(order.len());
    for &pass in order.iter().rev() {
        let needs = &needs_of_each_pass[pass];
        if !read_after.nothing_reads_what_it_writes(needs) {
            read_after.step_back_over(needs);
            run_last_first.push(pass);
        }
    }
    run_last_first.reverse();
    run_last_first
}
