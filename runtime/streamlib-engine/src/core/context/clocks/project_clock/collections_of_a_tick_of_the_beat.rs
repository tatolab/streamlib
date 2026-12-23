// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which members of the beat share one collection of a tick, read off the
//! graph alone. Members with nothing but members between them share one. Where
//! a node off the GPU sits on the path between two, it reads what the first
//! draws before the second can run, so the second is in a later collection
//! than the first.

use std::collections::{BTreeMap, BTreeSet};

/// How the nodes of a project's graph stand on its beat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NodesOnTheBeatAndTheirLinks {
    /// Each node on the beat by its depth on it.
    pub(crate) depth_of_each_node: BTreeMap<String, u32>,
    /// The source and the destination of each link, those of nodes off the
    /// beat among them.
    pub(crate) links: Vec<(String, String)>,
}

/// The depths, past one and up to another, among which a collection has to
/// start, so that members at the two are never in the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct DepthsACollectionStartsAmong {
    pub(super) up_to: u32,
    pub(super) past: u32,
}

/// The depths a tick of the beat starts a new collection at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CollectionsOfATickOfTheBeat {
    each_after_the_first_starts_at: BTreeSet<u32>,
}

impl CollectionsOfATickOfTheBeat {
    /// The fewest collections `nodes` takes, where `is_a_member` says which
    /// hand frame programs' ticks in, with one starting among each of `besides`
    /// too.
    pub(super) fn of_the_nodes(
        nodes: &NodesOnTheBeatAndTheirLinks,
        is_a_member: impl Fn(&str) -> bool,
        besides: impl IntoIterator<Item = DepthsACollectionStartsAmong>,
    ) -> Self {
        let mut starts_among =
            depths_a_collection_starts_among_for_nodes_off_the_gpu(nodes, is_a_member);
        starts_among.extend(besides);
        let mut starts = BTreeSet::new();
        // In order of the depth each ends at: started as late as that one
        // allows, a collection serves every other it falls among.
        for DepthsACollectionStartsAmong { up_to, past } in starts_among {
            if past < up_to && starts.range(past + 1..=up_to).next().is_none() {
                starts.insert(up_to);
            }
        }
        Self {
            each_after_the_first_starts_at: starts,
        }
    }

    /// The place among a tick's collections of the one a member `depth` deep
    /// on the beat is in.
    pub(super) fn place_of_the_one_at(&self, depth: u32) -> usize {
        self.each_after_the_first_starts_at.range(..=depth).count()
    }
}

/// The depths of each two members of `nodes` joined by a path through nodes
/// that are no members, one at least.
fn depths_a_collection_starts_among_for_nodes_off_the_gpu(
    nodes: &NodesOnTheBeatAndTheirLinks,
    is_a_member: impl Fn(&str) -> bool,
) -> BTreeSet<DepthsACollectionStartsAmong> {
    let mut downstream: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (source, destination) in &nodes.links {
        downstream.entry(source).or_default().push(destination);
    }
    let depth_of_the_member = |node: &str| {
        nodes
            .depth_of_each_node
            .get(node)
            .copied()
            .filter(|_| is_a_member(node))
    };
    let fed_by = |node: &str| downstream.get(node).cloned().unwrap_or_default();
    let mut starts_among = BTreeSet::new();
    for node in nodes.depth_of_each_node.keys() {
        let Some(past) = depth_of_the_member(node) else {
            continue;
        };
        let mut to_visit = fed_by(node);
        to_visit.retain(|next| depth_of_the_member(next).is_none());
        let mut visited: BTreeSet<&str> = to_visit.iter().copied().collect();
        while let Some(off_the_gpu) = to_visit.pop() {
            for next in fed_by(off_the_gpu) {
                match depth_of_the_member(next) {
                    Some(up_to) => {
                        starts_among.insert(DepthsACollectionStartsAmong { up_to, past });
                    }
                    None => {
                        if visited.insert(next) {
                            to_visit.push(next);
                        }
                    }
                }
            }
        }
    }
    starts_among
}
