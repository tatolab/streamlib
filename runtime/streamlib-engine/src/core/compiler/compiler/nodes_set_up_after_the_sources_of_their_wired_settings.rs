// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The nodes a compile builds are let set up in waves, so a node whose setting a Value wire
//! feeds, or whose Python value input a wire its source writes as it sets up feeds, is set up
//! after the node that wire comes from: once the source has set up,
//! the value it wrote, or none, is what the node is built with. A node no wire into a setting
//! waits on is let set up in the first wave, as every node was before.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use parking_lot::RwLock;

use crate::core::compiler::compiler_ops::ReaderOfALinkIntoASettingComponent;
use crate::core::compiler::compiler_ops::function_node_promotion::carries_what_its_source_writes_as_it_sets_up_into_a_python_value_input;
use crate::core::compiler::compiler_ops::unlinked_input_values_delivery::deliver_the_unlinked_input_values_of_each_node;
use crate::core::error::Result;
use crate::core::graph::{
    Graph, GraphEdgeWithComponents, GraphNodeWithComponents, NodeReadyBarrierHandle, NodeRunId,
    StateComponent,
};

/// The longest one compile's nodes wait, all waves together, for the sources of the wires into
/// their settings to set up before each is built with what its wires carried by then.
const LONGEST_WAIT_FOR_THE_SOURCES_OF_WIRES_INTO_SETTINGS: Duration = Duration::from_secs(30);

/// Let each node of `barrier_handles` set up, each delivered the values its unlinked inputs
/// read already: a node a wire into one of its settings comes into after the node
/// that wire comes from has set up, delivered again with each value that wire carried by then
/// as what it is built with. Nodes whose wires into their settings come from each other set up
/// together.
///
/// When a later wave's values are not handed over, the nodes of that wave and every wave after
/// it are never let set up, each failing as a node of a compile refused before its setup does,
/// and the refusal is answered as the compile's; the nodes of earlier waves are set up already.
pub(super) fn let_each_node_set_up_after_the_sources_of_the_wires_into_its_settings(
    graph_arc: &RwLock<Graph>,
    barrier_handles: Vec<(NodeRunId, NodeReadyBarrierHandle)>,
) -> Result<()> {
    let deadline = Instant::now() + LONGEST_WAIT_FOR_THE_SOURCES_OF_WIRES_INTO_SETTINGS;
    let (first_wave, mut later) = the_next_wave(graph_arc, barrier_handles);
    let mut set_up_last = let_each_set_up(first_wave);
    while !later.is_empty() {
        wait_until_each_has_set_up(graph_arc, &set_up_last, deadline);
        let (wave, after_it) = the_next_wave(graph_arc, later);
        let nodes: Vec<NodeRunId> = wave.iter().map(|(node, _)| node.clone()).collect();
        build_each_with_what_the_wires_into_its_settings_carried(graph_arc, &nodes);
        deliver_the_unlinked_input_values_of_each_node(graph_arc, &nodes)?;
        set_up_last = let_each_set_up(wave);
        later = after_it;
    }
    Ok(())
}

/// The nodes of `barrier_handles` to set up next, none of which a wire into one of its settings
/// waits on another of them for, and the rest; all of them together when each waits on another.
type TheNextWaveAndTheRest = (
    Vec<(NodeRunId, NodeReadyBarrierHandle)>,
    Vec<(NodeRunId, NodeReadyBarrierHandle)>,
);
pub(super) fn the_next_wave(
    graph_arc: &RwLock<Graph>,
    barrier_handles: Vec<(NodeRunId, NodeReadyBarrierHandle)>,
) -> TheNextWaveAndTheRest {
    let waiting_on_a_source =
        the_nodes_a_wire_into_a_setting_waits_on_among(&graph_arc.read(), &barrier_handles);
    let (later, now): TheNextWaveAndTheRest = barrier_handles
        .into_iter()
        .partition(|(node, _)| waiting_on_a_source.contains(node));
    if now.is_empty() {
        (later, Vec::new())
    } else {
        (now, later)
    }
}

/// Signal each node of `wave` to set up, answering the nodes signalled.
fn let_each_set_up(wave: Vec<(NodeRunId, NodeReadyBarrierHandle)>) -> Vec<NodeRunId> {
    wave.into_iter()
        .map(|(node, handle)| {
            tracing::trace!("[{}] Signaling CONTINUE", node);
            if handle.continue_sender.send(()).is_err() {
                tracing::warn!("[{}] Failed to signal CONTINUE", node);
            }
            node
        })
        .collect()
}

/// Have the reader of each wire into the settings of `nodes` hand over what it carried and has
/// not handed over yet, so those nodes are built with it.
pub(super) fn build_each_with_what_the_wires_into_its_settings_carried(
    graph_arc: &RwLock<Graph>,
    nodes: &[NodeRunId],
) {
    let graph = graph_arc.read();
    for node_run_id in nodes {
        for link in graph.traversal().v(node_run_id).in_e().iter() {
            if let Some(reader) = link.get::<ReaderOfALinkIntoASettingComponent>() {
                reader.hand_over_what_it_carried();
            }
        }
    }
}

/// Each of `barrier_handles`' nodes that a wire into one of its settings comes
/// into from another of them, which is to set up first, and each a wire into one of its Python
/// value inputs comes into from another that writes it as it sets up. Of the two, only a link
/// into a setting carries the engine's reader.
fn the_nodes_a_wire_into_a_setting_waits_on_among(
    graph: &Graph,
    barrier_handles: &[(NodeRunId, NodeReadyBarrierHandle)],
) -> HashSet<NodeRunId> {
    let still_to_set_up: HashSet<&NodeRunId> =
        barrier_handles.iter().map(|(node, _)| node).collect();
    barrier_handles
        .iter()
        .filter(|(node, _)| {
            graph.traversal().v(node).in_e().iter().any(|link| {
                let source = link.source().node_run_id();
                source != node
                    && still_to_set_up.contains(source)
                    && (link.has::<ReaderOfALinkIntoASettingComponent>()
                        || carries_what_its_source_writes_as_it_sets_up_into_a_python_value_input(
                            graph,
                            link.source(),
                            link.to_port(),
                        ))
            })
        })
        .map(|(node, _)| node.clone())
        .collect()
}

/// Wait until each of `nodes` has set up or failed, or `deadline` passes.
fn wait_until_each_has_set_up(graph_arc: &RwLock<Graph>, nodes: &[NodeRunId], deadline: Instant) {
    let states: Vec<_> = {
        let graph = graph_arc.read();
        nodes
            .iter()
            .filter_map(|node| {
                graph
                    .traversal()
                    .v(node)
                    .first()?
                    .get::<StateComponent>()
                    .map(StateComponent::clone_inner)
            })
            .collect()
    };
    for state in states {
        state.wait_until_setup_resolved(deadline);
    }
}
