// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The label a Python port's author sets with `Label("…")`, read off a described port.

use super::tests::{described_node_type_with_input_ports, read, refusal_of};

/// A float carried as a stream, the pin each input below declares.
static FLOAT_STREAM: std::sync::LazyLock<serde_json::Value> = std::sync::LazyLock::new(
    || serde_json::json!({"pin_type": {"kind": "is", "pin_type": {"type": "float"}}, "flow": "stream"}),
);

/// A node whose input `wet` carries the label "Wet level" and whose input `dry` carries none.
fn a_described_node_with_a_labelled_input() -> serde_json::Value {
    let mut described = described_node_type_with_input_ports(serde_json::json!([
        {"name": "wet", "description": "", "label": "Wet level", "pin_declaration": FLOAT_STREAM.clone()},
        {"name": "dry", "description": "", "pin_declaration": FLOAT_STREAM.clone()},
    ]));
    described["output_ports"][0]["label"] = serde_json::json!("Levels out");
    described
}

#[test]
fn a_ports_label_reaches_its_descriptor_and_a_port_without_one_has_none() {
    let declaration = read(&a_described_node_with_a_labelled_input()).expect("reads");
    let labels = |ports: &[streamlib_node_schema::descriptors::PortDescriptor]| {
        ports
            .iter()
            .map(|port| (port.name.clone(), port.label.clone()))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        labels(&declaration.descriptor.inputs),
        vec![
            ("wet".to_string(), Some("Wet level".to_string())),
            ("dry".to_string(), None),
        ]
    );
    assert_eq!(
        labels(&declaration.descriptor.outputs)[0].1.as_deref(),
        Some("Levels out")
    );
}

#[test]
fn a_label_of_no_words_or_not_a_string_is_refused_naming_the_port() {
    let mut empty = a_described_node_with_a_labelled_input();
    empty["input_ports"][0]["label"] = serde_json::json!("  ");
    let mut a_number = a_described_node_with_a_labelled_input();
    a_number["input_ports"][0]["label"] = serde_json::json!(3);

    for refused in [empty, a_number] {
        let refusal = refusal_of(&refused);
        assert!(
            refusal.contains("port \"wet\": label must be a string of words"),
            "{refusal}"
        );
    }
}
