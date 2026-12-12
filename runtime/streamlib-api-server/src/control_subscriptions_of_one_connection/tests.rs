// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib::sdk::nodes::NodeState;

use super::*;

/// A connection following a project's input values alone is sent `missed`, the change that tells
/// it to read the project again when its listener lost events or the project was loaded again, and
/// no other graph change; one following the graph is sent every graph change.
///
/// Mental-revert: sending a graph change only to a connection following the graph drops the
/// `missed` a follower of input values alone needs, so it never learns it missed a value.
#[test]
fn a_follower_of_input_values_alone_is_sent_missed_and_no_other_graph_change() {
    let following = |what| {
        let mut followed = ProjectFollowed::default();
        followed.follow(what);
        followed
    };
    let input_values_alone = following(WhatAConnectionFollowsOfAProject::InputValues);
    let graph = following(WhatAConnectionFollowsOfAProject::Graph);
    for change in [
        GraphChangeKindOnTheWire::Edited,
        GraphChangeKindOnTheWire::NodeStateChanged,
        GraphChangeKindOnTheWire::StartedOrEnded,
        GraphChangeKindOnTheWire::Missed,
    ] {
        assert!(graph.is_sent_the_graph_change(change), "{change:?}");
        assert_eq!(
            input_values_alone.is_sent_the_graph_change(change),
            change == GraphChangeKindOnTheWire::Missed,
            "{change:?}"
        );
    }
    assert!(!ProjectFollowed::default().is_sent_the_graph_change(GraphChangeKindOnTheWire::Missed));
}

/// The wire names a node's state as `graph` renders it.
///
/// Mental-revert: a wire spelling other than the engine's `Display` leaves a client reading
/// one name from `graph` and another from `graph_changed`.
#[test]
fn a_node_state_on_the_wire_is_spelled_as_graph_renders_it() {
    for node_state in [
        NodeState::Pending,
        NodeState::Idle,
        NodeState::Running,
        NodeState::Stopping,
        NodeState::Stopped,
        NodeState::Error,
        NodeState::Restarting,
    ] {
        assert_eq!(
            serde_json::to_value(NodeStateOnTheWire::from(node_state))
                .expect("a node state serializes"),
            serde_json::json!(node_state.to_string())
        );
    }
}
