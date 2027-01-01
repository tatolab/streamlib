// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The nodes a compile builds are let set up by it at once, but for a node whose setting a Value
//! wire feeds, or whose Python value input a wire its source writes as it sets up feeds: that one
//! waits for the node the wire comes from to set up, and the value it wrote, or none, is what the
//! node is built with. Only such a node waits: the compile ends with it waiting, so a source slow
//! to set up holds up no later edit.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::{Mutex, RwLock};

use crate::core::compiler::compiler_ops::ReaderOfALinkIntoASettingComponent;
use crate::core::compiler::compiler_ops::function_node_promotion::carries_what_its_source_writes_as_it_sets_up_into_a_python_value_input;
use crate::core::compiler::compiler_ops::unlinked_input_values_delivery::deliver_the_unlinked_input_values_of_each_node;
use crate::core::graph::{
    Graph, GraphEdgeWithComponents, GraphNodeWithComponents, NodeReadyBarrierHandle, NodeRunId,
    ObservableNodeState, StateComponent,
};
use crate::core::logging::ProjectLogRouteEntry;
use crate::core::nodes::NodeState;

/// The longest a node waits for the sources of the wires into its settings to set up before it
/// is built with what its wires carried by then.
const LONGEST_WAIT_FOR_THE_SOURCES_OF_WIRES_INTO_SETTINGS: Duration = Duration::from_secs(30);

/// How often a wait for one source looks again at what every waiting node waits on, as an edit
/// may have unwired one, or another source have set up first.
const WHAT_THE_WAITING_NODES_WAIT_ON_IS_READ_EVERY: Duration = Duration::from_millis(50);

/// The nodes of one project built and wired, and not let set up yet, as each waits for the
/// sources of the wires into its settings.
#[derive(Clone, Default)]
pub(super) struct NodesWaitingForTheSourcesOfTheirWiredSettings(
    Arc<Mutex<TheWaitingNodesAndWhetherAThreadLetsThemGo>>,
);

#[derive(Default)]
struct TheWaitingNodesAndWhetherAThreadLetsThemGo {
    waiting: HashMap<NodeRunId, ANodeWaiting>,
    /// Whether the thread letting each go runs; it ends once none waits.
    a_thread_lets_them_go: bool,
}

struct ANodeWaiting {
    let_it_set_up: NodeReadyBarrierHandle,
    /// When it stops waiting, whatever its sources did.
    at_the_latest: Instant,
}

impl NodesWaitingForTheSourcesOfTheirWiredSettings {
    /// Let each node of `barrier_handles` set up, each delivered the values its unlinked inputs
    /// read already: now, or, for a node a wire into one of its settings comes into from another
    /// of them, once the node that wire comes from has set up, delivered again with each value
    /// that wire carried by then as what it is built with. This waits for neither. Nodes whose
    /// wires into their settings come from each other set up together.
    ///
    /// A waiting node whose values are not handed over fails as one whose setup refused.
    pub(super) fn let_each_node_set_up_after_the_sources_of_the_wires_into_its_settings(
        &self,
        graph_arc: &Arc<RwLock<Graph>>,
        log_route: &Arc<ProjectLogRouteEntry>,
        barrier_handles: Vec<(NodeRunId, NodeReadyBarrierHandle)>,
    ) {
        let (first_wave, later) = the_next_wave(graph_arc, barrier_handles);
        let_each_set_up(first_wave);
        if later.is_empty() {
            return;
        }
        let at_the_latest = Instant::now() + LONGEST_WAIT_FOR_THE_SOURCES_OF_WIRES_INTO_SETTINGS;
        let mut held = self.0.lock();
        held.waiting
            .extend(later.into_iter().map(|(node, let_it_set_up)| {
                (
                    node,
                    ANodeWaiting {
                        let_it_set_up,
                        at_the_latest,
                    },
                )
            }));
        if held.a_thread_lets_them_go {
            return;
        }
        let waiting = self.clone();
        let graph = Arc::downgrade(graph_arc);
        let log_route = Arc::clone(log_route);
        let started = std::thread::Builder::new()
            .name("wired-settings".to_owned())
            .spawn(move || {
                let _entered_the_projects_log_route = log_route.enter_on_this_thread();
                waiting.let_each_go_once_its_sources_have_set_up(&graph);
            });
        match started {
            Ok(_) => held.a_thread_lets_them_go = true,
            Err(not_started) => {
                tracing::warn!(
                    "no thread starts to wait for the sources of wires into settings, so the \
                     nodes they feed set up at once: {not_started}"
                );
                let now = held
                    .waiting
                    .drain()
                    .map(|(node, waiting)| (node, waiting.let_it_set_up))
                    .collect();
                drop(held);
                build_each_with_what_its_wires_carried_and_let_it_set_up(graph_arc, now);
            }
        }
    }

    /// Have each of `nodes` that waits wait no more and never set up, so its thread ends: an edit
    /// takes it out, or builds it anew.
    pub(super) fn end_the_wait_of_each_leaving(&self, nodes: &[NodeRunId]) {
        let mut held = self.0.lock();
        for node in nodes {
            held.waiting.remove(node);
        }
    }

    /// Let each waiting node set up once its sources have, until none waits or the project's
    /// graph is gone.
    fn let_each_go_once_its_sources_have_set_up(&self, graph: &Weak<RwLock<Graph>>) {
        loop {
            let a_source_still_to_set_up = {
                let Some(graph) = graph.upgrade() else {
                    self.0.lock().a_thread_lets_them_go = false;
                    return;
                };
                let (now, a_source_still_to_set_up) = {
                    // The graph before the waiting nodes, the order every other lock of both takes.
                    let read = graph.read();
                    let mut held = self.0.lock();
                    if held.waiting.is_empty() {
                        held.a_thread_lets_them_go = false;
                        return;
                    }
                    let waiting = held.waiting.keys().cloned().collect();
                    let (mut now, a_source_still_to_set_up) =
                        those_whose_sources_have_set_up(&read, &waiting);
                    let reached = Instant::now();
                    now.extend(
                        held.waiting
                            .iter()
                            .filter(|(_, waiting)| waiting.at_the_latest <= reached)
                            .map(|(node, _)| node.clone()),
                    );
                    let now: Vec<(NodeRunId, NodeReadyBarrierHandle)> = now
                        .into_iter()
                        .filter_map(|node| {
                            let waiting = held.waiting.remove(&node)?;
                            Some((node, waiting.let_it_set_up))
                        })
                        .collect();
                    (now, a_source_still_to_set_up)
                };
                if !now.is_empty() {
                    build_each_with_what_its_wires_carried_and_let_it_set_up(&graph, now);
                    continue;
                }
                a_source_still_to_set_up
            };
            if let Some(source) = a_source_still_to_set_up {
                source.wait_until_setup_resolved(
                    Instant::now() + WHAT_THE_WAITING_NODES_WAIT_ON_IS_READ_EVERY,
                );
            }
        }
    }
}

/// Of `waiting` in `graph`, each node to let set up now, and one source still to set up that
/// another waits on. A node goes once no source of a wire into its settings is still to set up;
/// those that wait on each other alone go together.
fn those_whose_sources_have_set_up(
    graph: &Graph,
    waiting: &HashSet<NodeRunId>,
) -> (HashSet<NodeRunId>, Option<Arc<ObservableNodeState>>) {
    let mut a_source_still_to_set_up = None;
    let mut sources_waiting: HashMap<&NodeRunId, HashSet<NodeRunId>> = HashMap::new();
    let mut held_back: HashSet<&NodeRunId> = HashSet::new();
    for node in waiting {
        let (also_waiting, others): (HashSet<NodeRunId>, HashSet<NodeRunId>) =
            the_sources_a_node_sets_up_after(graph, node)
                .into_iter()
                .partition(|source| waiting.contains(source));
        sources_waiting.insert(node, also_waiting);
        let still_to_set_up = others
            .iter()
            .find_map(|source| the_state_of_a_node_still_to_set_up(graph, source));
        if let Some(state) = still_to_set_up {
            held_back.insert(node);
            a_source_still_to_set_up.get_or_insert(state);
        }
    }
    loop {
        let behind: Vec<&NodeRunId> = waiting
            .iter()
            .filter(|node| {
                !held_back.contains(node)
                    && sources_waiting[node]
                        .iter()
                        .any(|source| held_back.contains(source))
            })
            .collect();
        if behind.is_empty() {
            break;
        }
        held_back.extend(behind);
    }
    let free: HashSet<&NodeRunId> = waiting
        .iter()
        .filter(|node| !held_back.contains(node))
        .collect();
    let first: HashSet<NodeRunId> = free
        .iter()
        .filter(|node| sources_waiting[*node].is_empty())
        .map(|node| (*node).clone())
        .collect();
    let now = if first.is_empty() {
        free.into_iter().cloned().collect()
    } else {
        first
    };
    (now, a_source_still_to_set_up)
}

/// The state of `node` in `graph` while it has still to set up.
fn the_state_of_a_node_still_to_set_up(
    graph: &Graph,
    node: &NodeRunId,
) -> Option<Arc<ObservableNodeState>> {
    let state = graph
        .traversal()
        .v(node)
        .first()?
        .get::<StateComponent>()?
        .clone_inner();
    let current = state.current();
    (current.is_before_setup_completed() || current == NodeState::Restarting).then_some(state)
}

/// Build each of `nodes` with what the wires into its settings carried, and let it set up; one
/// not handed its values fails.
fn build_each_with_what_its_wires_carried_and_let_it_set_up(
    graph_arc: &RwLock<Graph>,
    nodes: Vec<(NodeRunId, NodeReadyBarrierHandle)>,
) {
    for (node, let_it_set_up) in nodes {
        let this_node = std::slice::from_ref(&node);
        build_each_with_what_the_wires_into_its_settings_carried(graph_arc, this_node);
        let Err(not_handed_over) =
            deliver_the_unlinked_input_values_of_each_node(graph_arc, this_node)
        else {
            let_each_set_up(vec![(node, let_it_set_up)]);
            continue;
        };
        tracing::error!(
            "[{node}] not handed what the wires into its settings carried: {not_handed_over}"
        );
        if let Some(state) = graph_arc
            .read()
            .traversal()
            .v(&node)
            .first()
            .and_then(|node| node.get::<StateComponent>())
        {
            state
                .clone_inner()
                .fail_with_the_setup_refusal(&not_handed_over);
        }
    }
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

/// Signal each node of `wave` to set up.
fn let_each_set_up(wave: Vec<(NodeRunId, NodeReadyBarrierHandle)>) {
    for (node, handle) in wave {
        tracing::trace!("[{}] Signaling CONTINUE", node);
        if handle.continue_sender.send(()).is_err() {
            tracing::warn!("[{}] Failed to signal CONTINUE", node);
        }
    }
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

/// Each of `barrier_handles`' nodes that sets up after another of them.
fn the_nodes_a_wire_into_a_setting_waits_on_among(
    graph: &Graph,
    barrier_handles: &[(NodeRunId, NodeReadyBarrierHandle)],
) -> HashSet<NodeRunId> {
    let still_to_set_up: HashSet<&NodeRunId> =
        barrier_handles.iter().map(|(node, _)| node).collect();
    barrier_handles
        .iter()
        .filter(|(node, _)| {
            the_sources_a_node_sets_up_after(graph, node)
                .iter()
                .any(|source| still_to_set_up.contains(source))
        })
        .map(|(node, _)| node.clone())
        .collect()
}

/// Each other node a wire into one of the settings of `node` comes from, and each a wire into one
/// of its Python value inputs comes from that writes it as it sets up. Of the two, only a link
/// into a setting carries the engine's reader.
fn the_sources_a_node_sets_up_after(graph: &Graph, node: &NodeRunId) -> HashSet<NodeRunId> {
    graph
        .traversal()
        .v(node)
        .in_e()
        .iter()
        .filter(|link| {
            link.source().node_run_id() != node
                && (link.has::<ReaderOfALinkIntoASettingComponent>()
                    || carries_what_its_source_writes_as_it_sets_up_into_a_python_value_input(
                        graph,
                        link.source(),
                        link.to_port(),
                    ))
        })
        .map(|link| link.source().node_run_id().clone())
        .collect()
}
