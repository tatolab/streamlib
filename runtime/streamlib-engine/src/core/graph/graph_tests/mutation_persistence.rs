// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::graph::{InputLinkPortRef, OutputLinkPortRef};

#[test]
fn test_component_mutation_persists() {
    let mut graph = test_graph();
    let id = graph
        .traversal_mut()
        .add_v(MockNode::Node::node(Default::default()))
        .expect("the node is named")
        .first()
        .expect("should create node")
        .id
        .to_string();

    graph
        .traversal_mut()
        .v(id.as_str())
        .first_mut()
        .unwrap()
        .insert(MockState(NodeState::Idle));

    {
        let node = graph.traversal_mut().v(id.as_str()).first_mut().unwrap();
        if let Some(state) = node.get_mut::<MockState>() {
            state.0 = NodeState::Running;
        }
    }

    let state = graph
        .traversal()
        .v(id.as_str())
        .first()
        .unwrap()
        .get::<MockState>()
        .unwrap();

    assert_eq!(state.0, NodeState::Running);
}

#[test]
fn test_arc_shared_component_modification() {
    let mut graph = test_graph();
    let id = graph
        .traversal_mut()
        .add_v(MockNode::Node::node(Default::default()))
        .expect("the node is named")
        .first()
        .expect("should create node")
        .id
        .to_string();

    let flag = MockSharedFlag::new();
    let flag_clone = flag.clone();

    graph
        .traversal_mut()
        .v(id.as_str())
        .first_mut()
        .unwrap()
        .insert(flag);

    flag_clone.raise();

    let stored_flag = graph
        .traversal()
        .v(id.as_str())
        .first()
        .unwrap()
        .get::<MockSharedFlag>()
        .unwrap();

    assert!(stored_flag.is_raised());
}

#[test]
fn test_drop_removes_node() {
    let mut graph = test_graph();
    let id = graph
        .traversal_mut()
        .add_v(MockNode::Node::node(Default::default()))
        .expect("the node is named")
        .first()
        .expect("should create node")
        .id
        .to_string();

    assert!(graph.traversal().v(id.as_str()).exists());

    graph.traversal_mut().v(id.as_str()).drop();

    assert!(!graph.traversal().v(id.as_str()).exists());
}

#[test]
fn test_drop_removes_link() {
    let mut graph = test_graph();

    let upproject_id = graph
        .traversal_mut()
        .add_v(MockOutputOnlyNode::Node::node(Default::default()))
        .expect("the node is named")
        .first()
        .expect("should create node")
        .id
        .to_string();
    let downproject_id = graph
        .traversal_mut()
        .add_v(MockInputOnlyNode::Node::node(Default::default()))
        .expect("the node is named")
        .first()
        .expect("should create node")
        .id
        .to_string();
    let link_id = graph
        .traversal_mut()
        .add_e(
            OutputLinkPortRef::new(&upproject_id, "out1"),
            InputLinkPortRef::new(&downproject_id, "in1"),
        )
        .first()
        .expect("link should be created")
        .id
        .to_string();

    assert!(graph.traversal().e(link_id.as_str()).exists());

    graph.traversal_mut().e(link_id.as_str()).drop();

    assert!(!graph.traversal().e(link_id.as_str()).exists());
}

/// A node dropped while another under its UUID replaced it leaves the values set live on the
/// replacement's inputs, and forgets them once no node holds the UUID.
///
/// Mental-revert: forgetting every value of the UUID as the old node leaves takes off the value
/// set live on the replacement in the same commit.
#[test]
fn a_node_dropped_after_its_replacement_leaves_the_replacements_live_values() {
    use crate::core::descriptors::NodeValueLifetime;
    use crate::core::graph::WhyTheNodeLeaves;
    use crate::core::test_support::add_mock_input_only;

    ensure_test_mocks_registered();
    let mut graph = Graph::new();
    let leaving: crate::core::graph::NodeRunId = add_mock_input_only(&mut graph).as_str().into();
    let replacement: crate::core::graph::NodeRunId =
        add_mock_input_only(&mut graph).as_str().into();
    let node_uuid = graph.traversal().v(&leaving).first().unwrap().node_uuid;
    graph
        .traversal_mut()
        .v(&replacement)
        .first_mut()
        .unwrap()
        .node_uuid = node_uuid;
    graph.live_input_values().set(
        node_uuid,
        "in1",
        Some(serde_json::json!(2)),
        NodeValueLifetime::Reset,
    );

    assert!(graph.drop_the_node(&leaving, WhyTheNodeLeaves::Removed));
    assert_eq!(
        graph.live_input_values().value_of(node_uuid, "in1"),
        Some(serde_json::json!(2))
    );

    assert!(graph.drop_the_node(&replacement, WhyTheNodeLeaves::Removed));
    assert_eq!(graph.live_input_values().value_of(node_uuid, "in1"), None);
}

/// A replacement under the UUID of a node dropped after it, whose input of the same name takes
/// other values than the leaving node's did, reads no value set live on the one before.
///
/// Mental-revert: keeping every value of an input the replacement names hands it a value set
/// under the declaration it replaced.
#[test]
fn a_replacement_whose_input_takes_other_values_inherits_none_set_on_the_node_before() {
    use crate::core::descriptors::NodeValueLifetime;
    use crate::core::graph::WhyTheNodeLeaves;
    use crate::core::test_support::add_mock_input_only;

    ensure_test_mocks_registered();
    let mut graph = Graph::new();
    let leaving: crate::core::graph::NodeRunId = add_mock_input_only(&mut graph).as_str().into();
    let replacement: crate::core::graph::NodeRunId =
        add_mock_input_only(&mut graph).as_str().into();
    let node_uuid = graph.traversal().v(&leaving).first().unwrap().node_uuid;
    {
        let replaced = graph.traversal_mut();
        let node = replaced.v(&replacement).first_mut().unwrap();
        node.node_uuid = node_uuid;
        let in1 = node
            .ports
            .inputs
            .iter_mut()
            .find(|input| input.name == "in1")
            .unwrap();
        in1.may_be_unset = !in1.may_be_unset;
    }
    graph.live_input_values().set(
        node_uuid,
        "in1",
        Some(serde_json::json!(2)),
        NodeValueLifetime::Reset,
    );

    assert!(graph.drop_the_node(&leaving, WhyTheNodeLeaves::Removed));
    assert_eq!(graph.live_input_values().value_of(node_uuid, "in1"), None);
}

/// While a node leaves beside its replacement, a set by their UUID finds the replacement, and the
/// replacement is built with no value its input does not take: those are forgotten before the
/// leaving node is dropped, and one set on the replacement meanwhile stays.
#[test]
fn a_replacement_standing_beside_the_node_it_replaces_is_found_and_takes_its_own_values() {
    use crate::core::descriptors::NodeValueLifetime;
    use crate::core::graph::{PendingDeletionComponent, WhyTheNodeLeaves};
    use crate::core::test_support::add_mock_input_only;

    ensure_test_mocks_registered();
    let mut graph = Graph::new();
    let leaving: crate::core::graph::NodeRunId = add_mock_input_only(&mut graph).as_str().into();
    let replacement: crate::core::graph::NodeRunId =
        add_mock_input_only(&mut graph).as_str().into();
    let node_uuid = graph.traversal().v(&leaving).first().unwrap().node_uuid;
    let set = |graph: &Graph, value: i64| {
        graph.live_input_values().set(
            node_uuid,
            "in1",
            Some(serde_json::json!(value)),
            NodeValueLifetime::Reset,
        );
    };
    {
        let node = graph.traversal_mut().v(&replacement).first_mut().unwrap();
        node.node_uuid = node_uuid;
        for input in &mut node.ports.inputs {
            input.may_be_unset = !input.may_be_unset;
        }
    }
    graph
        .traversal_mut()
        .v(&leaving)
        .first_mut()
        .unwrap()
        .insert(PendingDeletionComponent);
    assert_eq!(graph.node_by_uuid(node_uuid).unwrap().id, replacement);

    set(&graph, 2);
    let why = WhyTheNodeLeaves::Removed;
    assert!(graph.hand_the_values_set_live_to_the_replacement_of(&leaving, why));
    assert_eq!(graph.live_input_values().value_of(node_uuid, "in1"), None);

    set(&graph, 3);
    assert!(graph.drop_the_node_keeping_the_values_set_live(&leaving));
    assert_eq!(
        graph.live_input_values().value_of(node_uuid, "in1"),
        Some(serde_json::json!(3))
    );
}
