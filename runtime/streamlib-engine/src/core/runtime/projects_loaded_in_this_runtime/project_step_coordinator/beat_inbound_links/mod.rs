// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The reactive nodes that follow the project's beat. While the project runs
//! free of the step barrier, a continuous node that declares no interval runs
//! once on each tick, and a reactive node fed by one, directly or through other
//! reactive nodes, follows it: it runs once for each tick its beat inbound
//! links bring, rather than once for each input that arrives. Behind the
//! barrier every continuous node runs once each step, so a reactive node fed by
//! any of them follows it: it runs once each step, in its wave.
//!
//! A node is told its beat inbound links, and it never waits on a link the
//! graph no longer holds, so a rewiring told late changes one tick's run and
//! never holds a node.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::the_barriers_part_of_the_graph::{
    OneLinkOfTheGraph, TheBarriersPartOfTheGraph, WhereANodeIsTold,
    tell_a_helper_process_its_place_on_the_beat,
};
use super::waves::longest_chain_of_members_upstream_of_each_node;
use crate::core::graph::StepProgressReadingOfOneNode;
use crate::core::nodes::PlaceOnTheBeatToldToAFarSide;

/// The strongly connected component of each node `links` join, numbered: two
/// nodes share one when each reaches the other.
fn strongly_connected_component_of_each_node<'graph>(
    links: impl Iterator<Item = (&'graph str, &'graph str)> + Clone,
) -> HashMap<&'graph str, usize> {
    let mut downstream: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut upstream: HashMap<&str, Vec<&str>> = HashMap::new();
    for (source, destination) in links {
        downstream.entry(source).or_default().push(destination);
        upstream.entry(destination).or_default().push(source);
        downstream.entry(destination).or_default();
        upstream.entry(source).or_default();
    }
    let mut finished_in_order: Vec<&str> = Vec::with_capacity(downstream.len());
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    for &start in downstream.keys() {
        if !visited.insert(start) {
            continue;
        }
        let mut to_visit: Vec<(&str, usize)> = vec![(start, 0)];
        while let Some((node, next_link)) = to_visit.pop() {
            match downstream[node].get(next_link) {
                Some(&next) => {
                    to_visit.push((node, next_link + 1));
                    if visited.insert(next) {
                        to_visit.push((next, 0));
                    }
                }
                None => finished_in_order.push(node),
            }
        }
    }
    let mut component_of_each_node: HashMap<&str, usize> = HashMap::new();
    for (component, &root) in finished_in_order.iter().rev().enumerate() {
        if component_of_each_node.contains_key(root) {
            continue;
        }
        let mut to_visit = vec![root];
        component_of_each_node.insert(root, component);
        while let Some(node) = to_visit.pop() {
            for &before in &upstream[node] {
                if !component_of_each_node.contains_key(before) {
                    component_of_each_node.insert(before, component);
                    to_visit.push(before);
                }
            }
        }
    }
    component_of_each_node
}

/// The beat inbound links of each node in `reactive_node_ids`: its links from a
/// node in `node_ids_on_the_beat`, or from a reactive node that follows one
/// through reactive nodes alone. A reactive node that follows none has none,
/// and a link that closes a cycle of reactive nodes is none, since it brings
/// a tick only once the node it feeds has run on it.
pub(super) fn beat_inbound_links_of_each_reactive_node(
    node_ids_on_the_beat: &BTreeSet<String>,
    reactive_node_ids: &BTreeSet<String>,
    links: &[OneLinkOfTheGraph],
) -> BTreeMap<String, Vec<String>> {
    let links_reaching_a_reactive_node_from_the_beat_or_another = links
        .iter()
        .filter(|link| {
            reactive_node_ids.contains(&link.destination_node_run_id)
                && (node_ids_on_the_beat.contains(&link.source_node_run_id)
                    || reactive_node_ids.contains(&link.source_node_run_id))
        })
        .map(OneLinkOfTheGraph::ends);
    let nodes_on_the_beat_upstream = longest_chain_of_members_upstream_of_each_node(
        node_ids_on_the_beat,
        links_reaching_a_reactive_node_from_the_beat_or_another.clone(),
    );
    let component_of_each_node = strongly_connected_component_of_each_node(
        links_reaching_a_reactive_node_from_the_beat_or_another,
    );
    let follows_the_beat = |node_run_id: &str| {
        node_ids_on_the_beat.contains(node_run_id)
            || (reactive_node_ids.contains(node_run_id)
                && nodes_on_the_beat_upstream
                    .get(node_run_id)
                    .is_some_and(|upstream| *upstream > 0))
    };
    let closes_a_cycle = |link: &OneLinkOfTheGraph| {
        let (source, destination) = link.ends();
        component_of_each_node
            .get(source)
            .is_some_and(|component| component_of_each_node.get(destination) == Some(component))
    };
    reactive_node_ids
        .iter()
        .map(|reactive_node_id| {
            let beat_inbound_link_ids = links
                .iter()
                .filter(|link| {
                    &link.destination_node_run_id == reactive_node_id
                        && follows_the_beat(&link.source_node_run_id)
                        && !closes_a_cycle(link)
                })
                .map(|link| link.link_id.clone())
                .collect();
            (reactive_node_id.clone(), beat_inbound_link_ids)
        })
        .collect()
}

/// Whether a node of `step_progress` is one a reactive node fed by it follows:
/// behind the step barrier, a continuous node, which runs once each step; free
/// of it, a continuous node that declares no interval, which runs once on each
/// tick of the beat, while one on an interval of its own keeps its own timing.
pub(super) fn is_a_root_of_the_beat(
    step_progress: &StepProgressReadingOfOneNode,
    the_clock_steps: bool,
) -> bool {
    if the_clock_steps {
        step_progress.finishes_every_step && !step_progress.runs_when_an_input_arrives()
    } else {
        step_progress.runs_on_the_projects_beat()
    }
}

/// The beat inbound links of one reactive node of a project, read off its
/// graph, and where they are told.
pub(crate) struct BeatInboundLinksToTellOneReactiveNode {
    node_run_id: String,
    beat_inbound_link_ids: Arc<[String]>,
    told_at: WhereANodeIsTold,
}

/// The beat inbound links of each reactive node of `the_barriers_part`, with
/// the roots of the beat of a clock that steps when `the_clock_steps`.
pub(crate) fn beat_inbound_links_to_tell_the_reactive_nodes(
    the_barriers_part: &TheBarriersPartOfTheGraph,
    the_clock_steps: bool,
) -> Vec<BeatInboundLinksToTellOneReactiveNode> {
    let mut node_ids_on_the_beat = BTreeSet::new();
    let mut reactive_node_ids = BTreeSet::new();
    let mut where_each_is_told = HashMap::new();
    for node in &the_barriers_part.nodes {
        if is_a_root_of_the_beat(&node.step_progress, the_clock_steps) {
            node_ids_on_the_beat.insert(node.node_run_id.clone());
        }
        if let (true, Some(told_at)) = (
            node.step_progress.runs_when_an_input_arrives(),
            &node.told_at,
        ) {
            reactive_node_ids.insert(node.node_run_id.clone());
            where_each_is_told.insert(node.node_run_id.as_str(), told_at);
        }
    }
    beat_inbound_links_of_each_reactive_node(
        &node_ids_on_the_beat,
        &reactive_node_ids,
        &the_barriers_part.links,
    )
    .into_iter()
    .filter_map(|(node_run_id, beat_inbound_link_ids)| {
        let told_at = where_each_is_told.get(node_run_id.as_str())?;
        Some(BeatInboundLinksToTellOneReactiveNode {
            told_at: (*told_at).clone(),
            node_run_id,
            beat_inbound_link_ids: beat_inbound_link_ids.into(),
        })
    })
    .collect()
}

/// Tell each reactive node in `beat_inbound_links` its beat inbound links: a
/// node on this process's host directly, and a node in a helper process
/// through its lifecycle commands, which send a set the helper already holds
/// no more.
pub(super) fn tell_the_reactive_nodes_their_beat_inbound_links(
    beat_inbound_links: Vec<BeatInboundLinksToTellOneReactiveNode>,
) {
    for BeatInboundLinksToTellOneReactiveNode {
        node_run_id,
        beat_inbound_link_ids,
        told_at,
    } in beat_inbound_links
    {
        match told_at {
            WhereANodeIsTold::ItsHost(step_progress) => {
                step_progress.set_beat_inbound_link_ids(beat_inbound_link_ids);
            }
            WhereANodeIsTold::ItsHelperProcess(link_wiring) => {
                tell_a_helper_process_its_place_on_the_beat(
                    &node_run_id,
                    &link_wiring,
                    &PlaceOnTheBeatToldToAFarSide::ItsBeatInboundLinks(beat_inbound_link_ids),
                    "its beat inbound links",
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
