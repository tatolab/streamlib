// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a variable's nodes, and the links read through them, render as once
//! the project runs.

use super::tests::*;
use super::*;

#[test]
fn a_drawn_link_read_through_a_variable_says_what_its_running_link_converts_and_warns_of() {
    use streamlib_node_schema::pin_type::PinLinkWarning;
    use streamlib_runtime_client_contract::local_api_wire_contract::{
        PinLinkMarksOnTheWire, PinLinkWarningOnTheWire,
    };
    let vector_read_as_a_color = PinLinkWarningOnTheWire::of(&PinLinkWarning::VectorReadAsAColor);
    let resolution = resolved(a_camera_variable_read_by_two_displays()).unwrap();
    let warned_running_link = LinkOutput {
        marks: PinLinkMarksOnTheWire {
            free_conversion: true,
            warnings: vec![vector_read_as_a_color.clone()],
        },
        ..a_rendered_link("L2", ("camera", "video"), ("back", "video_in"))
    };
    let mut graph_response = GraphResponse {
        asset: None,
        display_name: None,
        project_id: None,
        clock: Default::default(),
        graphics_frames_in_flight: Default::default(),
        project_root: false,
        comps_that_do_not_read: Vec::new(),
        condition: None,
        nodes: vec![a_rendered_node("camera"), a_rendered_node("back")],
        links: vec![warned_running_link],
        references: Vec::new(),
        machine: "vm".to_string(),
        groups: Vec::new(),
        studio: None,
        function_node_pool: None,
        function_node_pool_handing_messages_on: None,
    };
    resolution
        .variables_as_drawn
        .render_into(&mut graph_response);

    let drawn = graph_response
        .links
        .iter()
        .find(|rendered| rendered.source.node == "get-camera-2")
        .expect("the get's drawn link renders");
    assert!(drawn.marks.free_conversion, "{drawn:?}");
    assert_eq!(drawn.marks.warnings, [vector_read_as_a_color], "{drawn:?}");
}

/// Mental-revert: rendering a get's `variable` as the String its type declares, and its `value`
/// with no type, leaves the menu with no choice and the output untyped.
#[test]
fn a_gets_variable_renders_as_a_menu_of_the_variables_it_may_read_and_its_value_of_its_setters_type()
 {
    use crate::core::descriptors::{PinDeclaration, PinType, PortDescriptor};
    let graph = serde_json::json!({
        "nodes": [
            {"name": "level", "type": "rig:Meter"},
            {"name": "set-level", "type": "tatolab.sdk:SetVariable",
             "input_values": {"variable": "level"}},
            {"name": "set-gain", "type": "tatolab.sdk:SetVariable",
             "input_values": {"variable": "gain"}},
            {"name": "get-level", "type": "tatolab.sdk:GetVariable",
             "input_values": {"variable": "level"}},
            {"name": "display", "type": "rig:Display"}
        ],
        "links": [
            {"source": {"node": "level", "port": "amount"}, "target": {"node": "set-level", "port": "value"}},
            {"source": {"node": "level", "port": "amount"}, "target": {"node": "set-gain", "port": "value"}},
            {"source": {"node": "get-level", "port": "value"}, "target": {"node": "display", "port": "amount_in"}}
        ]
    });
    let resolution = resolved(graph).unwrap();
    let amount = PortDescriptor::new(
        "amount",
        "How loud it is.",
        false,
        PinDeclaration::exactly(PinType::Float { exact_size: None }),
    );
    let mut level = a_rendered_node("level");
    level.ports.outputs = vec![GraphNodePortOnTheWire::from(&PortInfo::from(&amount))];
    let mut graph_response = GraphResponse {
        asset: None,
        display_name: None,
        project_id: None,
        clock: Default::default(),
        graphics_frames_in_flight: Default::default(),
        project_root: false,
        comps_that_do_not_read: Vec::new(),
        condition: None,
        nodes: vec![level, a_rendered_node("display")],
        links: Vec::new(),
        references: Vec::new(),
        machine: "vm".to_string(),
        groups: Vec::new(),
        studio: None,
        function_node_pool: None,
        function_node_pool_handing_messages_on: None,
    };
    resolution
        .variables_as_drawn
        .render_into(&mut graph_response);

    let node_named = |name: &str| {
        graph_response
            .nodes
            .iter()
            .find(|node| node.name == name)
            .unwrap_or_else(|| panic!("`{name}` renders"))
    };
    let pin_type_of =
        |port: &GraphNodePortOnTheWire| port.pin.as_ref().map(|pin| pin.pin_type.clone());
    let get = node_named("get-level");
    assert_eq!(
        pin_type_of(&get.ports.inputs[0]),
        Some(PinType::Menu {
            option_names: vec!["gain".to_string(), "level".to_string()],
        }),
        "{:?}",
        get.ports.inputs
    );
    let get_value = &get.ports.outputs[0];
    assert_eq!(get_value.name, "value");
    assert_eq!(
        pin_type_of(get_value),
        Some(PinType::Float { exact_size: None })
    );
    let set_value = node_named("set-level")
        .ports
        .inputs
        .iter()
        .find(|input| input.name == "value")
        .expect("a setter renders its `value`");
    assert_eq!(
        pin_type_of(set_value),
        None,
        "a setter's `value` takes any type"
    );
}

#[test]
fn a_get_whose_setter_holds_a_node_renders_its_value_of_any_type() {
    let graph = serde_json::json!({
        "nodes": [
            {"name": "connection", "type": "rig:Connection"},
            {"name": "set-connection", "type": "tatolab.sdk:SetVariable",
             "input_values": {"variable": "connection", "node_reference": {"node": "connection"}}},
            {"name": "get-connection", "type": "tatolab.sdk:GetVariable",
             "input_values": {"variable": "connection"}}
        ],
        "links": []
    });
    let resolution = resolved(graph).unwrap();
    let mut graph_response = GraphResponse {
        asset: None,
        display_name: None,
        project_id: None,
        clock: Default::default(),
        graphics_frames_in_flight: Default::default(),
        project_root: false,
        comps_that_do_not_read: Vec::new(),
        condition: None,
        nodes: vec![a_rendered_node("connection")],
        links: Vec::new(),
        references: Vec::new(),
        machine: "vm".to_string(),
        groups: Vec::new(),
        studio: None,
        function_node_pool: None,
        function_node_pool_handing_messages_on: None,
    };
    resolution
        .variables_as_drawn
        .render_into(&mut graph_response);
    let get = graph_response
        .nodes
        .iter()
        .find(|node| node.name == "get-connection")
        .expect("the get renders");
    assert_eq!(get.ports.outputs[0].name, "value");
    assert!(
        get.ports.outputs[0].pin.is_none(),
        "{:?}",
        get.ports.outputs
    );
}
