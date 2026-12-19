// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Graph order within one step. A step opens in waves: the continuous nodes
//! at depth 0, the ones no continuous node feeds, run first, and the
//! coordinator opens the next wave once everything the earlier waves wrote
//! has settled, so a continuous node runs in a step only after every
//! continuous node upstream of it ran in that step.
//!
//! A reactive node fed by a continuous node, directly or through reactive
//! nodes, follows the step too: it runs once in each step, in its wave, on what
//! reached it. A node's depth is the longest chain of continuous nodes and
//! followers upstream of it, counted through any other node between them. The coordinator opens the
//! waves by the depth each node says it waits at, never by the depth it last
//! told the node, so a depth that reaches a node late orders one step's runs
//! and never holds a step open.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::beat_inbound_links::{
    OneLinkOfTheGraph, beat_inbound_links_of_each_reactive_node, is_a_root_of_the_beat,
    the_links_inside_the_barrier,
};
use super::{StepLedgerLinkBaselines, StepLedgerReading};
use crate::core::graph::display_view_of_a_viewer::is_the_display_view_of_a_viewer_type;
use crate::core::graph::{
    Graph, GraphNodeWithComponents, GraphWeight, NodeMetrics, OutOfProcessLinkWiringComponent,
    StepProgressOfOneNode, StepProgressOfOneNodeComponent, StepProgressReadingOfOneNode,
};
use crate::core::nodes::{
    NotHandedToTheFarSide, OutOfProcessLinkWiringEnvelope, PlaceOnTheBeatToldToAFarSide,
};

/// A node's step progress as its host and, for a node run in a helper
/// process, its helper wrote it.
pub(super) fn step_progress_of_a_node(
    node: &crate::core::graph::GraphNode,
) -> StepProgressReadingOfOneNode {
    let step_progress_of_its_host = node
        .get::<StepProgressOfOneNodeComponent>()
        .map(|step_progress| step_progress.0.reading())
        .unwrap_or_default();
    match node
        .get::<NodeMetrics>()
        .and_then(|metrics| metrics.loss_counts.step_progress_its_helper_process_wrote())
    {
        Some(written_by_its_helper_process) => step_progress_of_its_host
            .with_what_its_helper_process_wrote(written_by_its_helper_process),
        None => step_progress_of_its_host,
    }
}

impl StepLedgerReading {
    /// The wave step `step_index` may open to on this reading: the shallowest
    /// depth a continuous node that has not finished the step waits at, once
    /// every other node is idle, no node inside the barrier is restarting its
    /// helper, and every link carries no bag beyond the ones
    /// `in_flight_before_the_ledger_saw_it` holds. `None` while anything
    /// written in the waves open is still settling, or no node waits on a wave.
    pub(crate) fn wave_that_may_open(
        &self,
        step_index: u64,
        in_flight_before_the_ledger_saw_it: &StepLedgerLinkBaselines,
    ) -> Option<u32> {
        let mut shallowest_waiting_depth: Option<u32> = None;
        for node in self.nodes_by_node_run_id.values() {
            if node.is_restarting_its_helper_inside_the_barrier || node.has_ended() {
                return None;
            }
            let step_progress = &node.step_progress;
            if step_progress.lets_the_step_close(step_index) {
                continue;
            }
            if !step_progress.finishes_every_step || step_progress.callbacks_in_flight != 0 {
                return None;
            }
            shallowest_waiting_depth = Some(
                shallowest_waiting_depth.map_or(step_progress.waits_at_depth, |depth| {
                    depth.min(step_progress.waits_at_depth)
                }),
            );
        }
        let every_link_settled = self.links_by_link_id.iter().all(|(link_id, link)| {
            link.bags_in_flight()
                <= in_flight_before_the_ledger_saw_it.bags_in_flight_when_first_seen(link_id)
        });
        shallowest_waiting_depth.filter(|_| every_link_settled)
    }
}

/// The depth of each node in `node_ids_in_each_step` among them, `links`
/// naming each link by its source's and its destination's node run id: the
/// longest chain of them upstream of it, counted through any other node
/// between them. A chain around a cycle stops growing once it is as long as
/// the graph has nodes.
pub(super) fn depths_of_the_nodes_in_each_step(
    node_ids_in_each_step: &BTreeSet<String>,
    links: &[(String, String)],
) -> BTreeMap<String, u32> {
    let chain_members_upstream =
        longest_chain_of_members_upstream_of_each_node(node_ids_in_each_step, links);
    node_ids_in_each_step
        .iter()
        .map(|node_id| {
            let depth = chain_members_upstream
                .get(node_id.as_str())
                .copied()
                .unwrap_or(0);
            (node_id.clone(), depth)
        })
        .collect()
}

/// The depth in each step of each node in `continuous_node_ids`, and of each
/// node in `reactive_node_ids` that follows them: one fed by a continuous node,
/// directly or through other reactive nodes.
pub(super) fn depths_of_the_continuous_nodes_and_their_followers(
    continuous_node_ids: &BTreeSet<String>,
    reactive_node_ids: &BTreeSet<String>,
    links: &[OneLinkOfTheGraph],
) -> BTreeMap<String, u32> {
    let mut node_ids_in_each_step = continuous_node_ids.clone();
    node_ids_in_each_step.extend(
        beat_inbound_links_of_each_reactive_node(continuous_node_ids, reactive_node_ids, links)
            .into_iter()
            .filter(|(_, beat_inbound_link_ids)| !beat_inbound_link_ids.is_empty())
            .map(|(follower_node_id, _)| follower_node_id),
    );
    let links: Vec<(String, String)> = links
        .iter()
        .map(|link| {
            (
                link.source_node_run_id.clone(),
                link.destination_node_run_id.clone(),
            )
        })
        .collect();
    depths_of_the_nodes_in_each_step(&node_ids_in_each_step, &links)
}

/// For each node `links` reach, the longest chain of `chain_member_ids` upstream of it,
/// `links` naming each link by its source's and its destination's node run id, counted through
/// any other node between them. A chain around a cycle stops growing once it is as long as the
/// graph has nodes. A node no member reaches is absent or zero.
pub(super) fn longest_chain_of_members_upstream_of_each_node<'graph>(
    chain_member_ids: &BTreeSet<String>,
    links: &'graph [(String, String)],
) -> HashMap<&'graph str, u32> {
    let node_count = links
        .iter()
        .flat_map(|(source, destination)| [source, destination])
        .chain(chain_member_ids)
        .collect::<BTreeSet<_>>()
        .len();
    let longest_chain = u32::try_from(node_count).unwrap_or(u32::MAX);
    let mut chain_members_upstream: HashMap<&str, u32> = HashMap::new();
    for _ in 0..node_count {
        let mut a_chain_grew = false;
        for (source, destination) in links {
            let through_the_source = chain_members_upstream
                .get(source.as_str())
                .copied()
                .unwrap_or(0)
                .saturating_add(u32::from(chain_member_ids.contains(source)))
                .min(longest_chain);
            let at_the_destination = chain_members_upstream
                .entry(destination.as_str())
                .or_insert(0);
            if through_the_source > *at_the_destination {
                *at_the_destination = through_the_source;
                a_chain_grew = true;
            }
        }
        if !a_chain_grew {
            break;
        }
    }
    chain_members_upstream
}

/// Where a node is told its depth in each step.
enum WhereItsDepthIsTold {
    ItsHost(Arc<StepProgressOfOneNode>),
    /// The node's helper process, with the depth the helper now running it
    /// last noted it waits at.
    ItsHelperProcess {
        link_wiring: Arc<OutOfProcessLinkWiringEnvelope>,
        waits_at_depth: u32,
    },
}

/// The depth one node of a project runs at in each step, read off its graph,
/// and where it is told.
pub(crate) struct DepthToTellOneNode {
    node_run_id: String,
    depth: u32,
    told_at: WhereItsDepthIsTold,
}

/// Read off `graph` the depth each continuous node and each reactive node that
/// follows them inside the step barrier runs at in each step. A viewer's
/// display view and any node or link outside the barrier take no part in the
/// order.
pub(crate) fn depths_to_tell_the_nodes_in_each_step(graph: &Graph) -> Vec<DepthToTellOneNode> {
    let mut node_ids_inside_the_barrier = BTreeSet::new();
    let mut continuous_node_ids = BTreeSet::new();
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
        let is_continuous = is_a_root_of_the_beat(&step_progress, true);
        if !is_continuous && !step_progress.runs_when_an_input_arrives {
            continue;
        }
        let told_at = match (
            node.get::<OutOfProcessLinkWiringComponent>(),
            node.get::<StepProgressOfOneNodeComponent>(),
        ) {
            (Some(link_wiring), _) => WhereItsDepthIsTold::ItsHelperProcess {
                link_wiring: link_wiring.0.clone(),
                waits_at_depth: step_progress.waits_at_depth,
            },
            (None, Some(step_progress)) => WhereItsDepthIsTold::ItsHost(step_progress.0.clone()),
            (None, None) => continue,
        };
        if is_continuous {
            continuous_node_ids.insert(node.id().to_string());
        } else {
            reactive_node_ids.insert(node.id().to_string());
        }
        where_each_is_told.insert(node.id().to_string(), told_at);
    }
    let links = the_links_inside_the_barrier(graph, &node_ids_inside_the_barrier);
    depths_of_the_continuous_nodes_and_their_followers(
        &continuous_node_ids,
        &reactive_node_ids,
        &links,
    )
    .into_iter()
    .filter_map(|(node_run_id, depth)| {
        let told_at = where_each_is_told.remove(&node_run_id)?;
        Some(DepthToTellOneNode {
            node_run_id,
            depth,
            told_at,
        })
    })
    .collect()
}

/// Tell each node in `depths` its depth in each step: a node on this
/// process's host directly, and a node in a helper process whenever the
/// helper running it does not yet wait at that depth. A helper started in
/// place of one that died waits at depth 0 until told again, so it is.
pub(super) fn tell_the_nodes_their_depths_in_each_step(depths: Vec<DepthToTellOneNode>) {
    for DepthToTellOneNode {
        node_run_id,
        depth,
        told_at,
    } in depths
    {
        match told_at {
            WhereItsDepthIsTold::ItsHost(step_progress) => {
                step_progress.set_depth_in_each_step(depth);
            }
            WhereItsDepthIsTold::ItsHelperProcess {
                link_wiring,
                waits_at_depth,
            } => {
                if waits_at_depth == depth {
                    continue;
                }
                match link_wiring.tell_a_far_side_past_its_setup_command_its_place_on_the_beat(
                    &PlaceOnTheBeatToldToAFarSide::ItsDepthInEachStep(depth),
                ) {
                    Ok(()) | Err(NotHandedToTheFarSide::NotSetUpYet) => {}
                    Err(NotHandedToTheFarSide::Refused(refusal)) => {
                        tracing::debug!(
                            "the helper process of the node `{node_run_id}` was not told its \
                             depth in each step: {refusal}"
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
