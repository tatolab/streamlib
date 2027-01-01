// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The graph written once the nodes an edit wires are between their runs: wiring a node in this
//! process takes that node, which its thread holds through its setup and through each of its
//! runs, a shader's compile included, so the graph is let go while such a run goes on, for every
//! other read and edit of it to go ahead.

use std::sync::Arc;

use parking_lot::{Mutex, RwLock, RwLockWriteGuard};

use super::{HowALinkIsWired, how_a_link_is_wired};
use crate::core::NodeRunId;
use crate::core::compiler::compiler_ops::function_node_island::the_sources_of_the_links_an_island_link_reads;
use crate::core::compiler::compiler_ops::leaves_with_the_ends_of_its_links;
use crate::core::graph::{
    Graph, GraphNodeWithComponents, LinkUniqueId, NodeInstanceComponent,
    OutOfProcessLinkWiringComponent,
};
use crate::core::nodes::NodeInstance;

/// How many runs of its nodes an edit waits out with the graph let go, so one that runs back to
/// back never puts the edit off for long: after these the edit keeps the graph and waits for the
/// run under way under it.
const RUNS_WAITED_OUT_WITH_THE_GRAPH_LET_GO: usize = 3;

/// The write lock of `graph`, taken while none of the nodes `nodes_wired` names in it runs, each
/// run under way waited out with the graph let go.
pub(crate) fn write_the_graph_between_the_runs_of(
    graph: &RwLock<Graph>,
    nodes_wired: impl Fn(&Graph) -> Vec<NodeRunId>,
) -> RwLockWriteGuard<'_, Graph> {
    for _ in 0..RUNS_WAITED_OUT_WITH_THE_GRAPH_LET_GO {
        let written = graph.write();
        let Some(running) = a_node_running_among(&written, &nodes_wired(&written)) else {
            return written;
        };
        drop(written);
        drop(running.lock());
    }
    graph.write()
}

/// The first of `node_ids` its thread holds now, among those wired in this process: a node in a
/// helper is wired through its link wiring, which no run of it holds.
fn a_node_running_among(graph: &Graph, node_ids: &[NodeRunId]) -> Option<Arc<Mutex<NodeInstance>>> {
    node_ids
        .iter()
        .filter_map(|node_id| graph.traversal().v(node_id).first())
        .filter(|node| !node.has::<OutOfProcessLinkWiringComponent>())
        .filter(|node| !leaves_with_the_ends_of_its_links(graph, &node.id))
        .filter_map(|node| node.get::<NodeInstanceComponent>())
        .find(|built| built.0.try_lock().is_none())
        .map(|built| Arc::clone(&built.0))
}

/// The nodes whose ports wiring or unwiring each of `links` of `graph` reaches in this process:
/// its source, and the node its channel is read at, the host of the island for a link into a
/// fused shader node. A link the engine reads into a setting reaches no reader, one carrying a
/// function node island the source of each link that island reads, and a call inside an island,
/// which has no channel, no node at all.
pub(super) fn the_nodes_these_links_are_wired_at(
    graph: &Graph,
    links: &[LinkUniqueId],
) -> Vec<NodeRunId> {
    links
        .iter()
        .filter_map(|link_id| graph.traversal().e(link_id).first())
        .flat_map(|link| {
            let source = link.source().node_run_id().clone();
            match how_a_link_is_wired(graph, &link.id) {
                Ok(
                    HowALinkIsWired::AsACallInsideAShaderNodeIsland
                    | HowALinkIsWired::AsACallInsideAFunctionNodeIsland,
                ) => Vec::new(),
                Ok(HowALinkIsWired::AsTheIslandItsReaderEvaluatesAtEachRead) => {
                    the_sources_of_the_links_an_island_link_reads(graph, &link.id)
                }
                Ok(HowALinkIsWired::ThroughAChannelReadByTheReaderOfItsFunctionNodeIsland) => {
                    vec![source]
                }
                Ok(HowALinkIsWired::ThroughAChannelIntoTheHostOfItsShaderNodeIsland(
                    host_input_port,
                )) => vec![source, host_input_port.node_run_id().clone()],
                Ok(HowALinkIsWired::ThroughAChannel) | Err(_) => {
                    let reader = link.to_port();
                    if graph.is_a_setting_whose_wire_the_engine_reads(
                        reader.node_run_id(),
                        reader.port_name(),
                    ) {
                        vec![source]
                    } else {
                        vec![source, reader.node_run_id().clone()]
                    }
                }
            }
        })
        .collect()
}
