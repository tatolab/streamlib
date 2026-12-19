// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The part of a project's graph inside the step barrier, read once each time
//! the coordinator tells the nodes their places on the beat: each node's step
//! progress and where it is told its place, and the links between them. A
//! viewer's display view and any node or link outside the barrier take no part.

use std::collections::HashSet;
use std::sync::Arc;

use crate::core::graph::display_view_of_a_viewer::{
    is_a_link_of_a_display_view_of_a_viewer, is_the_display_view_of_a_viewer_type,
};
use crate::core::graph::{
    Graph, GraphNode, GraphNodeWithComponents, GraphWeight, NodeMetrics,
    OutOfProcessLinkWiringComponent, StepProgressOfOneNode, StepProgressOfOneNodeComponent,
    StepProgressReadingOfOneNode,
};
use crate::core::nodes::{
    NotHandedToTheFarSide, OutOfProcessLinkWiringEnvelope, PlaceOnTheBeatToldToAFarSide,
};

/// A node's step progress as its host and, for a node run in a helper
/// process, its helper wrote it.
pub(super) fn step_progress_of_a_node(node: &GraphNode) -> StepProgressReadingOfOneNode {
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

/// One link of a graph, by its id and its source's and destination's node run ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OneLinkOfTheGraph {
    pub(super) link_id: String,
    pub(super) source_node_run_id: String,
    pub(super) destination_node_run_id: String,
}

impl OneLinkOfTheGraph {
    /// The node run ids of its source and its destination.
    pub(super) fn ends(&self) -> (&str, &str) {
        (&self.source_node_run_id, &self.destination_node_run_id)
    }
}

/// Where a node is told its place on the beat.
#[derive(Clone)]
pub(super) enum WhereANodeIsTold {
    /// On this process's host, directly.
    ItsHost(Arc<StepProgressOfOneNode>),
    /// In its helper process, through its lifecycle commands.
    ItsHelperProcess(Arc<OutOfProcessLinkWiringEnvelope>),
}

/// One node inside the step barrier.
pub(super) struct OneNodeInsideTheBarrier {
    pub(super) node_run_id: String,
    pub(super) step_progress: StepProgressReadingOfOneNode,
    /// `None` for a node that has neither host nor helper to tell yet.
    pub(super) told_at: Option<WhereANodeIsTold>,
}

/// The nodes inside the step barrier of a project's graph, and the links
/// between two of them.
pub(crate) struct TheBarriersPartOfTheGraph {
    pub(super) nodes: Vec<OneNodeInsideTheBarrier>,
    pub(super) links: Vec<OneLinkOfTheGraph>,
}

impl TheBarriersPartOfTheGraph {
    /// Read the part of `graph` inside the step barrier.
    pub(crate) fn read_off(graph: &Graph) -> Self {
        let nodes: Vec<OneNodeInsideTheBarrier> = graph
            .traversal()
            .v(())
            .iter()
            .filter(|node| !is_the_display_view_of_a_viewer_type(&node.node_type))
            .map(|node| (node, step_progress_of_a_node(node)))
            .filter(|(_, step_progress)| !step_progress.stands_outside_the_step_barrier)
            .map(|(node, step_progress)| OneNodeInsideTheBarrier {
                node_run_id: node.id().to_string(),
                step_progress,
                told_at: match (
                    node.get::<OutOfProcessLinkWiringComponent>(),
                    node.get::<StepProgressOfOneNodeComponent>(),
                ) {
                    (Some(link_wiring), _) => {
                        Some(WhereANodeIsTold::ItsHelperProcess(link_wiring.0.clone()))
                    }
                    (None, Some(step_progress)) => {
                        Some(WhereANodeIsTold::ItsHost(step_progress.0.clone()))
                    }
                    (None, None) => None,
                },
            })
            .collect();
        let node_run_ids_inside_the_barrier: HashSet<&str> =
            nodes.iter().map(|node| node.node_run_id.as_str()).collect();
        let is_inside_the_barrier =
            |node_run_id: &str| node_run_ids_inside_the_barrier.contains(node_run_id);
        let links = graph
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
                is_inside_the_barrier(&link.source_node_run_id)
                    && is_inside_the_barrier(&link.destination_node_run_id)
            })
            .collect();
        Self { nodes, links }
    }
}

/// Tell the helper process of the node `node_run_id`, through `link_wiring`,
/// its place on the beat: a helper not set up yet is told with its setup
/// command, and a refusal is logged as `what_it_is_told` not told.
pub(super) fn tell_a_helper_process_its_place_on_the_beat(
    node_run_id: &str,
    link_wiring: &OutOfProcessLinkWiringEnvelope,
    told: &PlaceOnTheBeatToldToAFarSide,
    what_it_is_told: &str,
) {
    match link_wiring.tell_a_far_side_past_its_setup_command_its_place_on_the_beat(told) {
        Ok(()) | Err(NotHandedToTheFarSide::NotSetUpYet) => {}
        Err(NotHandedToTheFarSide::Refused(refusal)) => {
            tracing::debug!(
                "the helper process of the node `{node_run_id}` was not told {what_it_is_told}: \
                 {refusal}"
            );
        }
    }
}
