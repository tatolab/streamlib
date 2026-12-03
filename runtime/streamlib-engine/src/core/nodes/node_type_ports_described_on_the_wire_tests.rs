// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;
use streamlib_runtime_client_contract::local_api_wire_contract::NodeTypeInputMode;

use super::NodeTypePortsDescribedOnTheWire;
use crate::core::descriptors::{
    FunctionNodeLanguage, NodeClassImportPath, NodeClassShortName, NodeDescriptor, NodeInputMode,
    NodeKind, PinDeclaration, PinType, PortDescriptor,
};

/// A node type of `node_kind` with one String input, `label`, that carries Records.
fn a_node_type_reading_a_string_as_records(node_kind: NodeKind) -> NodeDescriptor {
    NodeDescriptor {
        node_kind,
        ..NodeDescriptor::new(
            NodeClassShortName::new("Labeller").unwrap(),
            NodeClassImportPath::new("nodes.labels:Labeller").unwrap(),
            "",
        )
    }
    .with_input(PortDescriptor::new(
        "label",
        "",
        false,
        PinDeclaration::exactly(PinType::String {}),
    ))
}

/// A String input carrying Records takes no value on a process node, which reads a Records
/// input from its link alone, so it is described as a link alone with no value schema; on a
/// function node, which reads it whole, it takes a link or a value.
///
/// Mental-revert: describing the mode by the pin type alone describes the process node's input
/// as taking a value the engine refuses.
#[test]
fn an_input_takes_a_value_in_its_description_only_where_the_engine_sets_it_one() {
    let on_a_process_node = NodeTypePortsDescribedOnTheWire::of(
        &a_node_type_reading_a_string_as_records(NodeKind::Process),
    );
    let on_a_function_node = NodeTypePortsDescribedOnTheWire::of(
        &a_node_type_reading_a_string_as_records(NodeKind::Function {
            language: FunctionNodeLanguage::Python,
        }),
    );

    assert_eq!(
        on_a_process_node.inputs[0].mode,
        Some(NodeTypeInputMode::WireOnly)
    );
    assert_eq!(on_a_process_node.inputs[0].value_json_schema, None);
    assert_eq!(
        on_a_function_node.inputs[0].mode,
        Some(NodeTypeInputMode::WireOrValue)
    );
    assert_eq!(
        on_a_function_node.inputs[0].value_json_schema,
        Some(json!({ "type": "string" }))
    );
}

/// An input whose pin type never takes a wire, declaring no mode, is described as an input that
/// takes a value and no wire.
///
/// Mental-revert: describing it as a link alone, or as taking a wire, advertises a wire the link
/// check refuses.
#[test]
fn an_input_whose_pin_type_takes_no_wire_is_described_as_taking_a_value_and_no_wire() {
    let descriptor = NodeDescriptor::new(
        NodeClassShortName::new("Chooser").unwrap(),
        NodeClassImportPath::new("nodes.choose:Chooser").unwrap(),
        "",
    )
    .with_input(PortDescriptor::new(
        "kind",
        "",
        false,
        PinDeclaration::exactly(PinType::a_choice_of_any()),
    ));

    let described = NodeTypePortsDescribedOnTheWire::of(&descriptor);

    assert_eq!(
        described.inputs[0].mode,
        Some(NodeTypeInputMode::WireOrValue)
    );
    assert!(described.inputs[0].value_json_schema.is_some());
    assert!(!described.inputs[0].takes_a_wire);
}

/// Each input says whether it takes a wire as the link check rules: an input read each run and
/// a setting, read at setup or each run, take one; every setting of a `GraphInput` takes none.
///
/// Mental-revert: reading the mark from the mode alone says a `GraphInput`'s `port` takes one.
#[test]
fn each_input_says_whether_it_takes_a_wire_as_the_link_check_rules() {
    let float = || PinDeclaration::exactly(PinType::Float { exact_size: None });
    let an_input = |name: &str, mode: NodeInputMode| {
        PortDescriptor::new(name, "", false, float()).with_input_mode(mode)
    };
    let descriptor = NodeDescriptor::new(
        NodeClassShortName::new("Blur").unwrap(),
        NodeClassImportPath::new("nodes.blur:Blur").unwrap(),
        "",
    )
    .with_input(an_input("amount", NodeInputMode::WireOrValue))
    .with_input(an_input("radius", NodeInputMode::HandedToItsNode))
    .with_input(an_input("gain", NodeInputMode::HandedToItsNode));

    let takes_a_wire: Vec<(String, bool)> = NodeTypePortsDescribedOnTheWire::of(&descriptor)
        .inputs
        .into_iter()
        .map(|input| (input.port.name, input.takes_a_wire))
        .collect();
    assert_eq!(
        takes_a_wire,
        [
            ("amount".to_owned(), true),
            ("radius".to_owned(), true),
            ("gain".to_owned(), true),
        ]
    );

    let graph_input = NodeTypePortsDescribedOnTheWire::of(
        &crate::core::nodes::graph_interface_node_types::the_node_type_of_a_graph_input()
            .expect("the GraphInput node type"),
    );
    let port = graph_input
        .inputs
        .iter()
        .find(|input| input.port.name == "port")
        .expect("a GraphInput has a `port` setting");
    assert!(!port.takes_a_wire, "a GraphInput's settings take no wire");
}

/// Each port is described with the label its author set, and a port without one with none.
///
/// Mental-revert: describing every port with `label: None` drops what a person reads the port by.
#[test]
fn each_port_is_described_with_the_label_its_author_set() {
    let node_type = a_node_type_reading_a_string_as_records(NodeKind::Process)
        .with_input(
            PortDescriptor::new(
                "depth",
                "",
                false,
                PinDeclaration::exactly(PinType::Integer { exact_size: None }),
            )
            .with_label("Frame pool size"),
        )
        .with_output(
            PortDescriptor::new(
                "tally",
                "",
                true,
                PinDeclaration::exactly(PinType::Integer { exact_size: None }),
            )
            .with_label("Running tally"),
        );

    let described = NodeTypePortsDescribedOnTheWire::of(&node_type);

    let input_labels: Vec<Option<&str>> = described
        .inputs
        .iter()
        .map(|input| input.port.label.as_deref())
        .collect();
    assert_eq!(input_labels, vec![None, Some("Frame pool size")]);
    assert_eq!(described.outputs[0].label.as_deref(), Some("Running tally"));
}
