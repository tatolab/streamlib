// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::graph::{InputLinkPortRef, OutputLinkPortRef};

#[test]
fn test_compiler_create_phase_pattern() {
    let mut graph = test_graph();
    let id = graph
        .traversal_mut()
        .add_v(MockNode::Node::node(Default::default()))
        .expect("the node is named")
        .first()
        .expect("should create node")
        .id
        .to_string();

    {
        let node = graph.traversal_mut().v(id.as_str()).first_mut().unwrap();
        node.insert(MockNodeInstance);
        node.insert(MockState::default());
        node.insert(MockSharedFlag::new());
    }

    let node = graph.traversal().v(id.as_str()).first().unwrap();
    assert!(node.has::<MockNodeInstance>());
    assert!(node.has::<MockState>());
    assert!(node.has::<MockSharedFlag>());
}

#[test]
fn test_compiler_wire_phase_pattern() {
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

    {
        let link = graph
            .traversal_mut()
            .e(link_id.as_str())
            .first_mut()
            .unwrap();
        link.insert(MockLinkInstance::new(4));
    }

    let link = graph.traversal().e(link_id.as_str()).first().unwrap();
    assert!(link.has::<MockLinkInstance>());
}

#[test]
fn test_runtime_status_pattern() {
    let mut graph = test_graph();

    let id1 = graph
        .traversal_mut()
        .add_v(MockNode::Node::node(Default::default()))
        .expect("the node is named")
        .first()
        .expect("should create node")
        .id
        .to_string();
    let id2 = graph
        .traversal_mut()
        .add_v(MockNode::Node::node(Default::default()))
        .expect("the node is named")
        .first()
        .expect("should create node")
        .id
        .to_string();
    graph
        .traversal_mut()
        .add_v(MockNode::Node::node(Default::default()))
        .expect("the node is named");

    graph
        .traversal_mut()
        .v(id1.as_str())
        .first_mut()
        .unwrap()
        .insert(MockState(NodeState::Running));

    graph
        .traversal_mut()
        .v(id2.as_str())
        .first_mut()
        .unwrap()
        .insert(MockState(NodeState::Stopped));

    let node_states: Vec<(String, NodeState)> = graph
        .traversal()
        .v(())
        .has_component::<MockState>()
        .iter()
        .filter_map(|node| {
            let state = node.get::<MockState>()?;
            Some((node.id.to_string(), state.0))
        })
        .collect();

    assert_eq!(node_states.len(), 2);

    let states_map: std::collections::HashMap<_, _> = node_states.into_iter().collect();
    assert_eq!(states_map.get(&id1), Some(&NodeState::Running));
    assert_eq!(states_map.get(&id2), Some(&NodeState::Stopped));
}

#[test]
fn test_pipeline_topology() {
    let mut graph = test_graph();

    let upproject_id = graph
        .traversal_mut()
        .add_v(MockOutputOnlyNode::Node::node(Default::default()))
        .expect("the node is named")
        .first()
        .expect("should create node")
        .id
        .to_string();
    let middle_id = graph
        .traversal_mut()
        .add_v(MockNode::Node::node(Default::default()))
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

    graph.traversal_mut().add_e(
        OutputLinkPortRef::new(&upproject_id, "out1"),
        InputLinkPortRef::new(&middle_id, "in1"),
    );
    graph.traversal_mut().add_e(
        OutputLinkPortRef::new(&middle_id, "out1"),
        InputLinkPortRef::new(&downproject_id, "in1"),
    );

    assert_eq!(graph.traversal().v(()).ids().len(), 3);
    assert_eq!(graph.traversal().e(()).ids().len(), 2);
}
