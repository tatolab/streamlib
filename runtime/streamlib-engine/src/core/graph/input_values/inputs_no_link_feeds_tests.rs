// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::core::compiler::Compiler;
use crate::core::descriptors::{
    BundleMember, NodeClassImportPath, NodeClassShortName, NodeDescriptor, NodeInputMode,
    PinDeclaration, PinType, PortDescriptor,
};
use crate::core::graph::WhatTheLinksIntoAnInputFeed;
use crate::core::graph::input_values::the_values_of_the_inputs_no_link_feeds;
use crate::core::nodes::{NODE_REGISTRY, NodeSpec};

const GRADE: &str = "InputsNoLinkFeedsTestsGrade";

fn a_float(name: &str, default_value: Option<Value>) -> BundleMember {
    BundleMember {
        name: name.to_owned(),
        member_type: PinType::Float { exact_size: None },
        meaning: None,
        default_value,
    }
}

/// What a node with the Float `amount` and the bundle `tint`, both with a value, reads by itself
/// while links feed `fed`.
fn the_values_read_while_links_feed(
    fed: &[(&str, WhatTheLinksIntoAnInputFeed)],
) -> Map<String, Value> {
    let node_type = NodeClassImportPath::new(format!("{}::{GRADE}", module_path!())).unwrap();
    let input = |name, pin_type| {
        PortDescriptor::new(name, name, false, PinDeclaration::exactly(pin_type))
            .with_input_mode(NodeInputMode::WireOrValue)
    };
    static REGISTERED_ONCE_PER_PROCESS: std::sync::Once = std::sync::Once::new();
    REGISTERED_ONCE_PER_PROCESS.call_once(|| {
        let mut descriptor = NodeDescriptor::new(
            NodeClassShortName::new(GRADE).unwrap(),
            node_type.clone(),
            "a fixture",
        );
        descriptor.inputs = vec![
            input("amount", PinType::Float { exact_size: None }),
            input(
                "tint",
                PinType::Bundle {
                    name: None,
                    members: vec![a_float("red", None), a_float("blue", Some(json!(0.5)))],
                },
            ),
        ];
        NODE_REGISTRY
            .register_descriptor_only(descriptor)
            .expect("register the fixture descriptor");
    });
    let Value::Object(saved) = json!({ "amount": 0.25, "tint": { "red": 1.0 } }) else {
        unreachable!("an object is written above");
    };
    Compiler::new().scope(|graph, _tx| {
        let node_id = graph
            .traversal_mut()
            .add_v(
                NodeSpec::new(node_type, Value::Null)
                    .with_input_values_and_studio_fields(saved, Map::new()),
            )
            .expect("the node is named")
            .first()
            .expect("the node is created")
            .id
            .clone();
        let fed_by_input: HashMap<_, _> = fed
            .iter()
            .map(|(input, fed)| ((node_id.clone(), (*input).to_owned()), fed.clone()))
            .collect();
        let traversal = graph.traversal();
        let node = traversal.v(&node_id).first().expect("the node is held");
        the_values_of_the_inputs_no_link_feeds(graph, node, &fed_by_input)
    })
}

#[test]
fn an_input_or_a_member_a_link_feeds_is_left_out() {
    let read = |fed: &[_]| Value::Object(the_values_read_while_links_feed(fed));
    let feeding = WhatTheLinksIntoAnInputFeed::feeding;
    assert_eq!(
        read(&[]),
        json!({ "amount": 0.25, "tint": { "red": 1.0, "blue": 0.5 } })
    );
    assert_eq!(
        read(&[
            ("amount", feeding(true, &[])),
            ("tint", feeding(false, &["red"])),
        ]),
        json!({ "tint": { "blue": 0.5 } })
    );
    assert_eq!(
        read(&[("tint", feeding(false, &["red", "blue"]))]),
        json!({ "amount": 0.25 })
    );
}
