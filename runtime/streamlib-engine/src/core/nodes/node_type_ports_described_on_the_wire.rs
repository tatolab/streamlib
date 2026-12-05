// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A registered node type's inputs and outputs as `describe_node_types` answers them: each port
//! with its pin type, flow, mode, default, lifetime and the JSON Schema of a value it takes, and
//! each setting of a node type not yet typed as an input that takes no wire, with the schema of
//! its value.

use streamlib_runtime_client_contract::local_api_wire_contract::{
    NodeTypeInputDescribed, NodeTypeInputMode, NodeTypePinGroupDescribed, NodeTypePortDescribed,
    NodeTypePortPin,
};

use crate::core::descriptors::{
    NodeDescriptor, NodeInputMode, NodeKind, PinDeclaration, PortDescriptor,
};
use crate::core::graph::PortInfo;
use crate::core::graph::input_values::the_input_port_takes_a_value;

/// A registered node type's inputs and outputs.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeTypePortsDescribedOnTheWire {
    /// Each input port.
    pub inputs: Vec<NodeTypeInputDescribed>,
    /// Each output port.
    pub outputs: Vec<NodeTypePortDescribed>,
    /// Each pin group, its slot's ports each named as its pin.
    pub pin_groups: Vec<NodeTypePinGroupDescribed>,
}

impl NodeTypePortsDescribedOnTheWire {
    /// The inputs and outputs `descriptor` states.
    pub fn of(descriptor: &NodeDescriptor) -> Self {
        Self {
            inputs: descriptor
                .the_inputs_with_slots(&vec![0; descriptor.pin_groups.len()])
                .iter()
                .map(|port| {
                    let described = an_input_port_described(descriptor, port);
                    // A pin group's count takes no wire: its slots follow only the value set on it.
                    let counts_a_pin_group = descriptor
                        .pin_groups
                        .iter()
                        .any(|group| group.name == port.name);
                    NodeTypeInputDescribed {
                        takes_a_wire: described.takes_a_wire && !counts_a_pin_group,
                        ..described
                    }
                })
                .collect(),
            outputs: descriptor.outputs.iter().map(a_port_described).collect(),
            pin_groups: descriptor
                .pin_groups
                .iter()
                .map(|group| NodeTypePinGroupDescribed {
                    name: group.name.clone(),
                    documentation: group.description.clone(),
                    inputs: group
                        .inputs
                        .iter()
                        .map(|port| an_input_port_described(descriptor, port))
                        .collect(),
                    outputs: group.outputs.iter().map(a_port_described).collect(),
                })
                .collect(),
        }
    }
}

/// `port` as an output, or as the port part of an input: typed where it declares a pin, else
/// untyped.
fn a_port_described(port: &PortDescriptor) -> NodeTypePortDescribed {
    let declared = port.declared_pin();
    NodeTypePortDescribed {
        name: port.name.clone(),
        documentation: port.description.clone(),
        label: port.label.clone(),
        pin: declared.as_ref().map(|declared| NodeTypePortPin {
            pin_type: declared.pin_type.clone(),
            flow: declared.flow,
        }),
        annotations: declared
            .as_ref()
            .map(|declared| declared.annotations.clone())
            .unwrap_or_default(),
    }
}

/// `port`, an input of a node of the type `descriptor` describes, as an input: its mode, the
/// one it declares, else the one its pin type and the node's kind give it; whether a link may
/// end at it; and the JSON Schema of a value it takes, only where it takes one.
fn an_input_port_described(
    descriptor: &NodeDescriptor,
    port: &PortDescriptor,
) -> NodeTypeInputDescribed {
    let node_kind = descriptor.node_kind;
    let declared = port.declared_pin();
    let mode = port
        .input_mode
        .unwrap_or_else(|| the_mode_of_an_input_declaring_none(node_kind, port));
    let port_info = PortInfo {
        input_mode: Some(mode),
        ..PortInfo::from(port)
    };
    let takes_a_value = the_input_port_takes_a_value(Some(node_kind), &port_info);
    NodeTypeInputDescribed {
        port: a_port_described(port),
        mode: Some(NodeTypeInputMode::of(mode)),
        takes_a_wire: port_info.takes_a_wire_on_a_node_of(&descriptor.node_class_import_path),
        default_value: port.pin_default.clone(),
        lifetime: Some(port.lifetime),
        value_json_schema: declared
            .as_ref()
            .filter(|_| takes_a_value)
            .and_then(PinDeclaration::value_json_schema),
    }
}

/// The mode of `port`, an input of a node of `node_kind` that declares none: an input handed to
/// its node where its pin type never takes a wire; else a link alone where the engine sets it no
/// value, as on a type that holds none; else a link or a value.
fn the_mode_of_an_input_declaring_none(
    node_kind: NodeKind,
    port: &PortDescriptor,
) -> NodeInputMode {
    let port_info = PortInfo::from(port);
    if port_info
        .pin
        .as_ref()
        .is_some_and(|pin| !pin.pin_type.takes_a_wire())
    {
        return NodeInputMode::HandedToItsNode;
    }
    if the_input_port_takes_a_value(Some(node_kind), &port_info) {
        NodeInputMode::WireOrValue
    } else {
        NodeInputMode::WireOnly
    }
}
