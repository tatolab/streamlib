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
//! A continuous node on the beat runs on each tick on its own, so on a free clock it would race
//! the nodes feeding it that run on the same tick. It is told the links from those, on the beat
//! themselves or following it, and waits for the tick on them before it runs, for a part of a
//! tick at most; behind the barrier the waves order the two.
//!
//! A node is told its beat inbound links, and it never waits on a link the
//! graph no longer holds, so a rewiring told late changes one tick's run and
//! never holds a node.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::the_barriers_part_of_the_graph::{
    HowTheProjectsClockRuns, OneLinkOfTheGraph, TheBarriersNodesByHowTheyRun, WhereANodeIsTold,
    log_what_a_helper_process_was_not_told, tell_a_helper_process_its_place_in_each_step,
};
use super::waves::longest_chain_of_members_upstream_of_each_node;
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

/// The links of each node in `node_ids_on_the_beat` it waits on before it runs on a tick: from
/// another node on the beat, or a reactive node following it, one `beat_inbound_links` gives a
/// link, and closing no cycle, since the two ends of one would each wait on the other.
pub(super) fn links_each_node_on_the_beat_waits_on(
    node_ids_on_the_beat: &BTreeSet<String>,
    beat_inbound_links: &BTreeMap<String, Vec<String>>,
    links: &[OneLinkOfTheGraph],
) -> BTreeMap<String, Vec<String>> {
    let component_of_each_node =
        strongly_connected_component_of_each_node(links.iter().map(OneLinkOfTheGraph::ends));
    let writes_on_each_tick = |node_id: &str| {
        node_ids_on_the_beat.contains(node_id)
            || beat_inbound_links
                .get(node_id)
                .is_some_and(|link_ids| !link_ids.is_empty())
    };
    node_ids_on_the_beat
        .iter()
        .map(|node_id| {
            let link_ids_waited_on = links
                .iter()
                .filter(|link| {
                    let (source, destination) = link.ends();
                    destination == node_id
                        && writes_on_each_tick(source)
                        && component_of_each_node.get(source)
                            != component_of_each_node.get(destination)
                })
                .map(|link| link.link_id.clone())
                .collect();
            (node_id.clone(), link_ids_waited_on)
        })
        .collect()
}

impl TheBarriersNodesByHowTheyRun<'_> {
    /// The links each of its nodes on the beat waits on before it runs on a tick, among `links`,
    /// `beat_inbound_links` being those of its reactive nodes.
    pub(super) fn links_each_node_on_the_beat_waits_on(
        &self,
        beat_inbound_links: &BTreeMap<String, Vec<String>>,
        links: &[OneLinkOfTheGraph],
    ) -> BTreeMap<String, Vec<String>> {
        links_each_node_on_the_beat_waits_on(&self.roots_of_the_beat, beat_inbound_links, links)
    }

    /// The beat inbound links of each of its reactive nodes among `links`.
    pub(super) fn beat_inbound_links_of_each_reactive_node(
        &self,
        links: &[OneLinkOfTheGraph],
    ) -> BTreeMap<String, Vec<String>> {
        beat_inbound_links_of_each_reactive_node(
            &self.roots_of_the_beat,
            &self.reactive_node_ids,
            links,
        )
    }
}

/// The beat inbound links of one reactive node of a project, read off its
/// graph, and where they are told.
pub(crate) struct BeatInboundLinksToTellOneReactiveNode {
    node_run_id: String,
    beat_inbound_link_ids: Arc<[String]>,
    told_at: WhereANodeIsTold,
}

/// The beat inbound links of each reactive node of `by_how_they_run` that has
/// a host or a helper process to tell, `beat_inbound_links` as
/// [`TheBarriersNodesByHowTheyRun::beat_inbound_links_of_each_reactive_node`]
/// found them.
pub(super) fn beat_inbound_links_to_tell_the_reactive_nodes(
    by_how_they_run: &TheBarriersNodesByHowTheyRun<'_>,
    beat_inbound_links: BTreeMap<String, Vec<String>>,
) -> Vec<BeatInboundLinksToTellOneReactiveNode> {
    beat_inbound_links
        .into_iter()
        .filter_map(|(node_run_id, beat_inbound_link_ids)| {
            let told_at = by_how_they_run
                .where_each_is_told
                .get(node_run_id.as_str())?
                .told_at
                .clone();
            Some(BeatInboundLinksToTellOneReactiveNode {
                told_at,
                node_run_id,
                beat_inbound_link_ids: beat_inbound_link_ids.into(),
            })
        })
        .collect()
}

/// Tell each reactive node in `beat_inbound_links` its beat inbound links: a
/// node on this process's host directly, and a node in a helper process
/// through its lifecycle commands, which send a set the helper already holds
/// no more. On a clock running free of the step barrier, a helper not set up
/// yet takes them with its setup command.
pub(super) fn tell_the_reactive_nodes_their_beat_inbound_links(
    beat_inbound_links: Vec<BeatInboundLinksToTellOneReactiveNode>,
    how_the_clock_runs: HowTheProjectsClockRuns,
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
            WhereANodeIsTold::ItsHelperProcess(link_wiring) => match how_the_clock_runs {
                HowTheProjectsClockRuns::RunningFree => log_what_a_helper_process_was_not_told(
                    &node_run_id,
                    link_wiring.tell_the_far_side_its_beat_inbound_links_on_a_free_clock(
                        beat_inbound_link_ids,
                    ),
                    "its beat inbound links",
                ),
                HowTheProjectsClockRuns::SteppingBehindTheBarrier => {
                    tell_a_helper_process_its_place_in_each_step(
                        &node_run_id,
                        &link_wiring,
                        &PlaceOnTheBeatToldToAFarSide::ItsBeatInboundLinks(beat_inbound_link_ids),
                        "its beat inbound links",
                    );
                }
            },
        }
    }
}

#[cfg(test)]
mod tests;
