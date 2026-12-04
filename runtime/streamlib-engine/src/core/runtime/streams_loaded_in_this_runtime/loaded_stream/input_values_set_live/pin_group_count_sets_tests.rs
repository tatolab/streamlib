// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A saved set of a pin group's count gives the node the slots it says and announces the graph's
//! change, so whoever draws the graph draws them and the next commit wires them.

use parking_lot::RwLock;
use serde_json::{Value, json};

use super::super::live_graph_edits::set_the_saved_value_and_hand_it_over;
use crate::core::compiler::compiler_ops::function_node_island::tests::{
    a_function_node_type, a_graph_resolving_these_function_node_types, add_a_node,
};
use crate::core::descriptors::{PinDeclaration, PinGroupDescriptor, PinType, PortDescriptor};
use crate::core::graph::{Graph, NodeRunId};
use crate::core::pubsub::RuntimeEvent;

const TAPS_NODE_TYPE: &str = "test_ops:taps";

/// A graph holding one node of a type whose pin group `taps` holds one Float input `tap` each.
fn a_graph_holding_a_taps_node() -> (RwLock<Graph>, NodeRunId) {
    let taps = a_function_node_type(TAPS_NODE_TYPE, &[], &["result"]).with_pin_group(
        PinGroupDescriptor::new(
            "taps",
            "each tap",
            vec![
                PortDescriptor::new(
                    "tap",
                    "",
                    true,
                    PinDeclaration::exactly(PinType::Float { exact_size: None }),
                )
                .with_delivery_profile("newest"),
            ],
            Vec::new(),
        ),
    );
    let mut graph = a_graph_resolving_these_function_node_types([taps]);
    let node = add_a_node(&mut graph, TAPS_NODE_TYPE, Value::Null);
    (RwLock::new(graph), node)
}

fn the_tap_inputs_of(graph: &Graph, node: &NodeRunId) -> Vec<String> {
    graph
        .traversal()
        .v(node)
        .first()
        .expect("the graph holds the node")
        .ports
        .inputs
        .iter()
        .map(|port| port.name.clone())
        .filter(|name| name.starts_with("taps."))
        .collect()
}

/// Mental-revert: announcing the graph's change only for an input held on the graph leaves a
/// count that adds or takes out a slot unannounced, so Tato Studio draws no new element and the
/// running node's new port is never wired until another edit changes the graph.
#[test]
fn a_count_that_adds_or_takes_out_slots_announces_the_graphs_change() {
    let (graph, node) = a_graph_holding_a_taps_node();

    let grown = set_the_saved_value_and_hand_it_over(&graph, &node, "taps", None, Some(json!(3)))
        .expect("the count is set");
    assert!(grown.contains(&RuntimeEvent::GraphDidChange), "{grown:?}");
    assert_eq!(
        the_tap_inputs_of(&graph.read(), &node),
        ["taps.0.tap", "taps.1.tap", "taps.2.tap"]
    );

    let shrunk = set_the_saved_value_and_hand_it_over(&graph, &node, "taps", None, Some(json!(1)))
        .expect("the count is set");
    assert!(shrunk.contains(&RuntimeEvent::GraphDidChange), "{shrunk:?}");
    assert_eq!(the_tap_inputs_of(&graph.read(), &node), ["taps.0.tap"]);

    let a_tap_value =
        set_the_saved_value_and_hand_it_over(&graph, &node, "taps.0.tap", None, Some(json!(0.5)))
            .expect("the tap's value is set");
    assert!(
        !a_tap_value.contains(&RuntimeEvent::GraphDidChange),
        "a value that adds or takes out no port changes no graph: {a_tap_value:?}"
    );
}
