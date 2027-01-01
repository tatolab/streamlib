// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The order the lists of one compile are submitted in, as
//! [`order_of_the_lists`] says.

use super::kept_for_each_subresource::Reached;
use super::what_a_pass_needs::NeedsOfAPass;
use super::{AfterTheGraph, GraphResourceKey, RenderGraphOfOneCompile};

/// One subresource of a graph: a resource by its place, a layer and a level.
type SubresourceOfAGraph = (usize, u32, u32);

/// One subresource whichever graph names it: a resource by its key, a layer
/// and a level.
type SubresourceOfAnyGraph = (GraphResourceKey, u32, u32);

/// What a compiled graph reads and never writes, and what it writes, each
/// sorted and named once. What its passes hold for themselves alone is
/// neither: it orders no list, however many write it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReadsAndWritesOfAGraph {
    only_read: Vec<SubresourceOfAGraph>,
    written: Vec<SubresourceOfAGraph>,
}

impl ReadsAndWritesOfAGraph {
    /// What the passes of `graph` in `order` read and write.
    pub(super) fn of_the_passes(
        graph: &RenderGraphOfOneCompile,
        needs_of_each_pass: &[NeedsOfAPass],
        order: &[usize],
    ) -> Self {
        let mut only_read = Vec::new();
        let mut written = Vec::new();
        // Many passes read the whole of one texture, which is noted once.
        let mut whole_is_noted = vec![[false; 2]; graph.resources.len()];
        for (place, reached, scope) in order
            .iter()
            .flat_map(|pass| needs_of_each_pass[*pass].each())
            .filter(|(place, ..)| {
                graph.resources[*place].after_the_graph != AfterTheGraph::HeldForThePassesAlone
            })
        {
            let writes = scope.writes_anything();
            if reached == Reached::TheWhole
                && std::mem::replace(&mut whole_is_noted[place][usize::from(writes)], true)
            {
                continue;
            }
            let touched = if writes { &mut written } else { &mut only_read };
            match reached {
                Reached::TheWhole => touched.extend(
                    graph.resources[place]
                        .every_subresource()
                        .map(|(layer, level)| (place, layer, level)),
                ),
                Reached::OneSubresource((layer, level)) => touched.push((place, layer, level)),
            }
        }
        for touched in [&mut only_read, &mut written] {
            touched.sort_unstable();
            touched.dedup();
        }
        only_read.retain(|named| written.binary_search(named).is_err());
        Self { only_read, written }
    }
}

/// Why one list of a compile runs after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunsAfter {
    /// It only reads something the other writes.
    ToReadWhatItWrites,
    /// It writes something the other writes, and is given after it.
    ToWriteOverIt,
    /// It signals past a value the other reserved, which readers were told of.
    PastTheValueItReserved,
}

/// Which lists of a compile each of them runs after, by their places.
struct WhatEachListRunsAfter(Vec<Vec<Option<RunsAfter>>>);

impl WhatEachListRunsAfter {
    fn of(lists: &[Option<(&RenderGraphOfOneCompile, &ReadsAndWritesOfAGraph)>]) -> Self {
        let each_recorded = || {
            lists.iter().enumerate().filter_map(|(list, touched)| {
                touched.map(|(graph, touched)| (list, graph, touched))
            })
        };
        let named_in = |graph: &RenderGraphOfOneCompile,
                        (place, layer, level): SubresourceOfAGraph| {
            (graph.resources[place].key, layer, level)
        };
        let mut writes: Vec<(SubresourceOfAnyGraph, usize)> = each_recorded()
            .flat_map(|(list, graph, touched)| {
                touched
                    .written
                    .iter()
                    .map(move |&written| (named_in(graph, written), list))
            })
            .collect();
        writes.sort_unstable();
        let mut runs_after = vec![vec![None; lists.len()]; lists.len()];
        for (list, graph, touched) in each_recorded() {
            for &read in &touched.only_read {
                let read = named_in(graph, read);
                let first = writes.partition_point(|(written, _)| *written < read);
                for (_, writer) in writes[first..]
                    .iter()
                    .take_while(|(written, _)| *written == read)
                {
                    runs_after[list][*writer] = Some(RunsAfter::ToReadWhatItWrites);
                }
            }
        }
        for writes_of_one_subresource in writes.chunk_by(|(one, _), (next, _)| one == next) {
            for pair in writes_of_one_subresource.windows(2) {
                let (earlier, later) = (pair[0].1, pair[1].1);
                runs_after[later][earlier] = Some(RunsAfter::ToWriteOverIt);
            }
        }
        Self(runs_after)
    }

    /// Whether the order given already runs each list after those it does.
    fn holds_in_the_order_given(&self) -> bool {
        self.0
            .iter()
            .enumerate()
            .all(|(list, runs_after)| runs_after[list..].iter().all(Option::is_none))
    }

    /// The first order, by the places given, that runs each list after those
    /// it does; `None` where some run after each other in a ring.
    fn first_order(&self) -> Option<Vec<usize>> {
        let mut still_to_run: Vec<usize> = (0..self.0.len()).collect();
        let mut order = Vec::with_capacity(still_to_run.len());
        while !still_to_run.is_empty() {
            let next = still_to_run.iter().position(|&list| {
                still_to_run
                    .iter()
                    .all(|&other| self.0[list][other].is_none())
            })?;
            order.push(still_to_run.remove(next));
        }
        Some(order)
    }

    /// Run `later` after `earlier`, whose reserved value it signals past,
    /// unless `earlier` runs after it already.
    fn run_after_the_value_reserved_by(&mut self, later: usize, earlier: usize) {
        if !self.runs_after_at_any_remove(earlier, later) {
            self.0[later][earlier].get_or_insert(RunsAfter::PastTheValueItReserved);
        }
    }

    /// Whether `list` runs after `other`, directly or through lists between.
    fn runs_after_at_any_remove(&self, list: usize, other: usize) -> bool {
        let mut reached = vec![false; self.0.len()];
        let mut to_follow = vec![list];
        while let Some(followed) = to_follow.pop() {
            for (before, why) in self.0[followed].iter().enumerate() {
                if why.is_some() && !std::mem::replace(&mut reached[before], true) {
                    to_follow.push(before);
                }
            }
        }
        reached[other]
    }

    /// The first order that runs each list after those it does, once every
    /// ring is broken.
    fn first_order_breaking_every_ring(&mut self) -> Vec<usize> {
        loop {
            if let Some(order) = self.first_order() {
                return order;
            }
            self.let_the_first_of_a_ring_read_what_was_there_before();
        }
    }

    /// Take the list given first of those on a ring off every ring it is on,
    /// by letting it run ahead of each writer it reads from that runs after
    /// it in turn. Two writers run in the order given, so what puts the first
    /// of a ring behind another list of the ring is always a read.
    fn let_the_first_of_a_ring_read_what_was_there_before(&mut self) {
        let Some(list) = (0..self.0.len()).find(|&list| self.runs_after_at_any_remove(list, list))
        else {
            return;
        };
        for writer in 0..self.0.len() {
            if self.0[list][writer] == Some(RunsAfter::ToReadWhatItWrites)
                && self.runs_after_at_any_remove(writer, list)
            {
                self.0[list][writer] = None;
            }
        }
    }
}

/// The places of `lists` in the order to submit them in: a list that only
/// reads what another writes runs after the writer.
///
/// Two lists writing one subresource run in the order given, and one that
/// reads what it also writes is a writer of it. Where lists would run after
/// each other in a ring, the one of them given first runs ahead of the
/// writers that close the ring, and reads what was there before them. The
/// lists otherwise run in the order given. A list not recorded, `None`, reads
/// and writes nothing.
pub(crate) fn order_of_the_lists(
    lists: &[Option<(&RenderGraphOfOneCompile, &ReadsAndWritesOfAGraph)>],
) -> Vec<usize> {
    let the_order_given = || (0..lists.len()).collect();
    if lists.iter().flatten().count() < 2 {
        return the_order_given();
    }
    let mut runs_after = WhatEachListRunsAfter::of(lists);
    if runs_after.holds_in_the_order_given() {
        return the_order_given();
    }
    runs_after.first_order_breaking_every_ring()
}

/// The order [`order_of_the_lists`] gives `lists`, with the places of those
/// that run in it after one of `left`, the places of lists submitted once the
/// rest are: each has to be submitted after it too. So does the first list of
/// each pair of `signals_past`, which signals past a value the second reserved
/// on something both only read, unless the second runs after it.
pub(crate) fn order_of_the_lists_with_those_run_after(
    lists: &[Option<(&RenderGraphOfOneCompile, &ReadsAndWritesOfAGraph)>],
    left: &[usize],
    signals_past: &[(usize, usize)],
) -> (Vec<usize>, Vec<usize>) {
    let mut runs_after = WhatEachListRunsAfter::of(lists);
    // Added once no ring is left: none of them closes one.
    runs_after.first_order_breaking_every_ring();
    for &(later, earlier) in signals_past {
        runs_after.run_after_the_value_reserved_by(later, earlier);
    }
    let order = runs_after.first_order_breaking_every_ring();
    let run_after_one_left = (0..lists.len())
        .filter(|list| {
            !left.contains(list)
                && left
                    .iter()
                    .any(|&left| runs_after.runs_after_at_any_remove(*list, left))
        })
        .collect();
    (order, run_after_one_left)
}
