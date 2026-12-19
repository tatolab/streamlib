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

use super::waves::{longest_chain_of_members_upstream_of_each_node, step_progress_of_a_node};
use crate::core::graph::display_view_of_a_viewer::{
    is_a_link_of_a_display_view_of_a_viewer, is_the_display_view_of_a_viewer_type,
};
use crate::core::graph::{
    Graph, GraphNodeWithComponents, GraphWeight, OutOfProcessLinkWiringComponent,
    StepProgressOfOneNode, StepProgressOfOneNodeComponent, StepProgressReadingOfOneNode,
};
use crate::core::nodes::{
    NotHandedToTheFarSide, OutOfProcessLinkWiringEnvelope, PlaceOnTheBeatToldToAFarSide,
};

/// One link of a graph, by its id and its source's and destination's node run ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OneLinkOfTheGraph {
    pub(super) link_id: String,
    pub(super) source_node_run_id: String,
    pub(super) destination_node_run_id: String,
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
    let links_reaching_a_reactive_node_from_the_beat_or_another: Vec<(String, String)> = links
        .iter()
        .filter(|link| {
            reactive_node_ids.contains(&link.destination_node_run_id)
                && (node_ids_on_the_beat.contains(&link.source_node_run_id)
                    || reactive_node_ids.contains(&link.source_node_run_id))
        })
        .map(|link| {
            (
                link.source_node_run_id.clone(),
                link.destination_node_run_id.clone(),
            )
        })
        .collect();
    let nodes_on_the_beat_upstream = longest_chain_of_members_upstream_of_each_node(
        node_ids_on_the_beat,
        &links_reaching_a_reactive_node_from_the_beat_or_another,
    );
    let follows_the_beat = |node_run_id: &str| {
        node_ids_on_the_beat.contains(node_run_id)
            || (reactive_node_ids.contains(node_run_id)
                && nodes_on_the_beat_upstream
                    .get(node_run_id)
                    .is_some_and(|upstream| *upstream > 0))
    };
    let reaches = |from: &str, to: &str| {
        let mut reached: BTreeSet<&str> = BTreeSet::from([from]);
        let mut to_visit = vec![from];
        while let Some(node_run_id) = to_visit.pop() {
            for (source, destination) in &links_reaching_a_reactive_node_from_the_beat_or_another {
                if source == node_run_id && reached.insert(destination.as_str()) {
                    to_visit.push(destination.as_str());
                }
            }
        }
        reached.contains(to)
    };
    reactive_node_ids
        .iter()
        .map(|reactive_node_id| {
            let beat_inbound_link_ids = links
                .iter()
                .filter(|link| {
                    &link.destination_node_run_id == reactive_node_id
                        && follows_the_beat(&link.source_node_run_id)
                        && !reaches(&link.destination_node_run_id, &link.source_node_run_id)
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
        step_progress.finishes_every_step && !step_progress.runs_when_an_input_arrives
    } else {
        step_progress.runs_on_the_projects_beat
    }
}

/// The links of `graph` between two nodes of `node_ids_inside_the_barrier`,
/// a viewer's display view's links left out.
pub(super) fn the_links_inside_the_barrier(
    graph: &Graph,
    node_ids_inside_the_barrier: &BTreeSet<String>,
) -> Vec<OneLinkOfTheGraph> {
    graph
        .traversal()
        .e(())
        .iter()
        .filter(|link| !is_a_link_of_a_display_view_of_a_viewer(graph, link))
        .map(|link| OneLinkOfTheGraph {
            link_id: link.id.to_string(),
            source_node_run_id: link.source().node_run_id().to_string(),
            destination_node_run_id: link.to_port().node_run_id().to_string(),
        })
        .filter(|link| {
            node_ids_inside_the_barrier.contains(&link.source_node_run_id)
                && node_ids_inside_the_barrier.contains(&link.destination_node_run_id)
        })
        .collect()
}

/// Where a reactive node is told its beat inbound links.
enum WhereTheyAreTold {
    ItsHost(Arc<StepProgressOfOneNode>),
    ItsHelperProcess(Arc<OutOfProcessLinkWiringEnvelope>),
}

/// The beat inbound links of one reactive node of a project, read off its
/// graph, and where they are told.
pub(crate) struct BeatInboundLinksToTellOneReactiveNode {
    node_run_id: String,
    beat_inbound_link_ids: Arc<[String]>,
    told_at: WhereTheyAreTold,
}

/// Read off `graph` the beat inbound links of each reactive node inside the
/// step barrier, with the roots of the beat of a clock that steps when
/// `the_clock_steps`. A viewer's display view and any node or link outside the
/// barrier take no part.
pub(crate) fn beat_inbound_links_to_tell_the_reactive_nodes(
    graph: &Graph,
    the_clock_steps: bool,
) -> Vec<BeatInboundLinksToTellOneReactiveNode> {
    let mut node_ids_inside_the_barrier = BTreeSet::new();
    let mut node_ids_on_the_beat = BTreeSet::new();
    let mut reactive_node_ids = BTreeSet::new();
    let mut where_each_is_told = HashMap::new();
    for node in graph.traversal().v(()).iter() {
        if is_the_display_view_of_a_viewer_type(&node.node_type) {
            continue;
        }
        let step_progress = step_progress_of_a_node(node);
        if step_progress.stands_outside_the_step_barrier {
            continue;
        }
        node_ids_inside_the_barrier.insert(node.id().to_string());
        if is_a_root_of_the_beat(&step_progress, the_clock_steps) {
            node_ids_on_the_beat.insert(node.id().to_string());
        }
        if !step_progress.runs_when_an_input_arrives {
            continue;
        }
        let told_at = match (
            node.get::<OutOfProcessLinkWiringComponent>(),
            node.get::<StepProgressOfOneNodeComponent>(),
        ) {
            (Some(link_wiring), _) => WhereTheyAreTold::ItsHelperProcess(link_wiring.0.clone()),
            (None, Some(step_progress)) => WhereTheyAreTold::ItsHost(step_progress.0.clone()),
            (None, None) => continue,
        };
        reactive_node_ids.insert(node.id().to_string());
        where_each_is_told.insert(node.id().to_string(), told_at);
    }
    let links = the_links_inside_the_barrier(graph, &node_ids_inside_the_barrier);
    beat_inbound_links_of_each_reactive_node(&node_ids_on_the_beat, &reactive_node_ids, &links)
        .into_iter()
        .filter_map(|(node_run_id, beat_inbound_link_ids)| {
            let told_at = where_each_is_told.remove(&node_run_id)?;
            Some(BeatInboundLinksToTellOneReactiveNode {
                node_run_id,
                beat_inbound_link_ids: beat_inbound_link_ids.into(),
                told_at,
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
            WhereTheyAreTold::ItsHost(step_progress) => {
                if step_progress.beat_inbound_link_ids().as_ref() != Some(&beat_inbound_link_ids) {
                    step_progress.set_beat_inbound_link_ids(beat_inbound_link_ids);
                }
            }
            WhereTheyAreTold::ItsHelperProcess(link_wiring) => {
                match link_wiring.tell_a_far_side_past_its_setup_command_its_place_on_the_beat(
                    &PlaceOnTheBeatToldToAFarSide::ItsBeatInboundLinks(beat_inbound_link_ids),
                ) {
                    Ok(()) | Err(NotHandedToTheFarSide::NotSetUpYet) => {}
                    Err(NotHandedToTheFarSide::Refused(refusal)) => {
                        tracing::debug!(
                            "the helper process of the node `{node_run_id}` was not told its \
                             beat inbound links: {refusal}"
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
