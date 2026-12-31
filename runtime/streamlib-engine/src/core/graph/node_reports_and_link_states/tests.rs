// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::*;
use crate::core::graph::{
    GraphEdgeWithComponents, InputLinkPortRef, LinkState, LinkStateComponent, NodeMetrics,
    ObservableNodeState, OutputLinkPortRef,
};
use crate::core::nodes::NodeState;
use crate::core::test_support::{add_mock_input_only, add_mock_output_only};

/// Two running nodes and the wired link between them, beside the state of the one read from.
fn two_running_nodes_and_their_link() -> (Graph, NodeRunId, Arc<ObservableNodeState>) {
    let mut graph = Graph::new();
    let source: NodeRunId = add_mock_output_only(&mut graph).into();
    let sink: NodeRunId = add_mock_input_only(&mut graph).into();
    let [state, _] = [&source, &sink].map(|node| {
        let state = StateComponent::new(NodeState::Running);
        let inner = state.clone_inner();
        let node = graph.traversal_mut().v(node).first_mut();
        node.expect("the node is held").insert(state);
        inner
    });
    graph
        .traversal_mut()
        .add_e(
            OutputLinkPortRef::new(&source, "video"),
            InputLinkPortRef::new(&sink, "video"),
        )
        .first()
        .expect("the two connect");
    the_link_comes_to(&mut graph, LinkState::Wired);
    (graph, source, state)
}

fn the_link_comes_to(graph: &mut Graph, state: LinkState) {
    let link = graph.traversal_mut().e(()).first_mut();
    link.expect("the link is held")
        .insert(LinkStateComponent(state));
}

/// Mental-revert: leave any of these out, and a window shows what it read first until its next
/// unrelated change.
#[test]
fn each_thing_a_node_reports_and_each_link_state_makes_a_difference() {
    let (mut graph, _, state) = two_running_nodes_and_their_link();
    let mut last_seen = NodeReportsAndLinkStates::read_off(&graph);
    let mut is_told = |graph: &Graph| {
        let seen = NodeReportsAndLinkStates::read_off(graph);
        let differs = seen != last_seen;
        last_seen = seen;
        differs
    };
    assert!(!is_told(&graph), "nothing changed");

    state.note_that_process_raised(|| "ValueError: every must be odd".to_owned());
    assert!(is_told(&graph), "a raise");
    state.note_that_process_ran_cleanly();
    assert!(is_told(&graph), "the end of a raise");
    state.note_why_the_node_is_not_ready(Some("`riv_path` is not set".to_owned()));
    assert!(is_told(&graph), "a node that is not ready");
    for path in ["/World/Chair", "/World/Armchair"] {
        let row = serde_json::from_value(serde_json::json!({ "path": path, "kind": "Mesh" }));
        state.note_the_contents_of_the_node(Some(vec![row.unwrap()].into()));
        assert!(is_told(&graph), "a node that holds {path}");
    }
    the_link_comes_to(&mut graph, LinkState::Error);
    assert!(is_told(&graph), "a link whose wiring failed");
    assert!(!is_told(&graph), "nothing changed since");
}

/// Mental-revert: count a drop as a change, and a project that falls behind has every window read
/// its whole graph twice a second.
#[test]
fn a_nodes_counts_and_times_make_no_difference() {
    let (mut graph, source, _) = two_running_nodes_and_their_link();
    let before = NodeReportsAndLinkStates::read_off(&graph);

    let node = graph.traversal_mut().v(&source).first_mut();
    node.expect("the node is held")
        .insert(NodeMetrics::default());

    assert_eq!(NodeReportsAndLinkStates::read_off(&graph), before);
}
