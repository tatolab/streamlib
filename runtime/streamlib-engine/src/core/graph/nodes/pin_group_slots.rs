// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The slots of a node's pin groups: each holds as many as the node's value of its count input,
//! the input named after the group, says, and never fewer than reach its last linked slot; a node
//! holding no count holds as many as its links and its slots' values reach. Every link added or
//! taken out of a graph, and every value set on a node, gives the node the slots this holds.

use std::sync::Arc;

use petgraph::Direction;
use petgraph::graph::{DiGraph, NodeIndex};

use super::{GraphNode, PortInfo};
use crate::core::PortDirection;
use crate::core::descriptors::{PIN_GROUP_MOST_SLOTS, PinGroupDescriptor, PinGroupSlotPort};
use crate::core::graph::{GraphEdgeWithComponents, Link, PendingDeletionComponent};

impl GraphNode {
    /// Hold `pin_groups`, the pin groups the node's type declares.
    pub(crate) fn hold_the_pin_groups_of_its_type(
        &mut self,
        pin_groups: Arc<[PinGroupDescriptor]>,
    ) {
        self.pin_groups = pin_groups;
    }

    /// The pin groups the node's type declares.
    pub fn pin_groups(&self) -> &[PinGroupDescriptor] {
        &self.pin_groups
    }

    /// The pin group and slot port `port_name` names on this node; `None` for a port of no
    /// group.
    pub fn the_pin_group_slot_of<'name>(
        &self,
        port_name: &'name str,
    ) -> Option<(&PinGroupDescriptor, PinGroupSlotPort<'name>)> {
        let slot_port = PinGroupSlotPort::named(port_name)?;
        self.pin_groups
            .iter()
            .find(|group| group.holds_the_slot_port(port_name))
            .map(|group| (group, slot_port))
    }

    /// The pin group whose slots the input `input_name` counts: the group it is named after;
    /// `None` for an input of no group's name.
    pub fn the_pin_group_counted_by(&self, input_name: &str) -> Option<&PinGroupDescriptor> {
        self.pin_groups
            .iter()
            .find(|group| group.is_counted_by(input_name))
    }

    /// How many slots each of its pin groups holds now, in the order they are declared.
    pub(crate) fn slot_counts_held(&self) -> Vec<usize> {
        self.pin_groups
            .iter()
            .map(|group| {
                self.ports
                    .inputs
                    .iter()
                    .chain(&self.ports.outputs)
                    .filter(|port| group.holds_the_slot_port(&port.name))
                    .filter_map(|port| PinGroupSlotPort::named(&port.name))
                    .map(|port| port.slot + 1)
                    .max()
                    .unwrap_or(0)
            })
            .collect()
    }

    /// Hold `slot_counts` slots in its pin groups, in the order they are declared: each port of a
    /// slot it still holds kept as it is, each port of a new slot as its group declares it, each
    /// slot beyond taken out. Answers whether a port came or went.
    fn hold_slot_counts(&mut self, slot_counts: &[usize]) -> bool {
        if self.slot_counts_held() == slot_counts {
            return false;
        }
        let pin_groups = Arc::clone(&self.pin_groups);
        let of_no_group = |port: &PortInfo| {
            !pin_groups
                .iter()
                .any(|group| group.holds_the_slot_port(&port.name))
        };
        for direction in [PortDirection::Input, PortDirection::Output] {
            let held = std::mem::take(self.ports.on_mut(direction));
            let (mut ports, mut slot_ports): (Vec<PortInfo>, Vec<PortInfo>) =
                held.into_iter().partition(of_no_group);
            for (group, count) in pin_groups.iter().zip(slot_counts) {
                for slot in 0..*count {
                    let (inputs, outputs) = group.the_ports_of_slot(slot);
                    let declared = match direction {
                        PortDirection::Input => inputs,
                        PortDirection::Output => outputs,
                    };
                    for port in &declared {
                        let kept = slot_ports
                            .iter()
                            .position(|held| held.name == port.name)
                            .map(|at| slot_ports.swap_remove(at));
                        ports.push(kept.unwrap_or_else(|| PortInfo::from(port)));
                    }
                }
            }
            *self.ports.on_mut(direction) = ports;
        }
        let values = self.the_values_its_port_facts_read();
        self.stream_facts_of_output_ports()
            .hold_the_output_ports(&self.ports.outputs, Some(&values));
        true
    }
}

/// The port of node `node_index` each of its links reaches, on either end.
fn the_ports_its_links_reach(
    graph: &DiGraph<GraphNode, Link>,
    node_index: NodeIndex,
) -> impl Iterator<Item = &str> {
    let into_it = graph
        .edges_directed(node_index, Direction::Incoming)
        .map(|edge| edge.weight().to_port().port_name());
    let out_of_it = graph
        .edges_directed(node_index, Direction::Outgoing)
        .map(|edge| edge.weight().source().port_name());
    into_it.chain(out_of_it)
}

/// The last slot index a link of node `node_index` that is not pending deletion reaches in
/// `group`, on either end; `None` when no link reaches one.
fn the_last_slot_its_standing_links_reach(
    graph: &DiGraph<GraphNode, Link>,
    node_index: NodeIndex,
    group: &PinGroupDescriptor,
) -> Option<usize> {
    let into_it = graph
        .edges_directed(node_index, Direction::Incoming)
        .filter(|edge| !edge.weight().has::<PendingDeletionComponent>())
        .map(|edge| edge.weight().to_port().port_name());
    let out_of_it = graph
        .edges_directed(node_index, Direction::Outgoing)
        .filter(|edge| !edge.weight().has::<PendingDeletionComponent>())
        .map(|edge| edge.weight().source().port_name());
    into_it
        .chain(out_of_it)
        .filter(|port_name| group.holds_the_slot_port(port_name))
        .filter_map(|port_name| PinGroupSlotPort::named(port_name).map(|port| port.slot))
        .max()
}

/// Give node `node_index` of `graph` the slots its pin groups hold by its links and its values:
/// as many as its count input says and never fewer than reach its last linked slot, each at most
/// [`PIN_GROUP_MOST_SLOTS`]. A link pending deletion still reaches its slot until it is
/// taken out. Answers whether a port came or went.
pub(crate) fn reshape_the_pin_group_slots_of(
    graph: &mut DiGraph<GraphNode, Link>,
    node_index: NodeIndex,
) -> bool {
    let Some(node) = graph.node_weight(node_index) else {
        return false;
    };
    if node.pin_groups.is_empty() {
        return false;
    }
    let slot_counts: Vec<usize> = node
        .pin_groups
        .iter()
        .map(|group| {
            group.the_slot_count_held(
                &node.input_values,
                the_ports_its_links_reach(graph, node_index),
            )
        })
        .collect();
    graph[node_index].hold_slot_counts(&slot_counts)
}

/// Grow the pin group of node `node_index` that holds the port `port_name` of `direction`, so it
/// holds that port, when the slot it names is past the group's last and within
/// [`PIN_GROUP_MOST_SLOTS`]: a saved graph's links reach their slots in any order. Any other
/// name leaves the node as it is.
pub(crate) fn grow_a_pin_group_to_hold_the_port(
    graph: &mut DiGraph<GraphNode, Link>,
    node_index: NodeIndex,
    direction: PortDirection,
    port_name: &str,
) {
    let Some(node) = graph.node_weight_mut(node_index) else {
        return;
    };
    if node
        .ports
        .the_one_a_name_finds(direction, port_name)
        .is_some()
    {
        return;
    }
    let Some(group_index) = node
        .pin_groups
        .iter()
        .position(|group| group.holds_the_slot_port(port_name))
    else {
        return;
    };
    let Some(slot_port) = PinGroupSlotPort::named(port_name) else {
        return;
    };
    if slot_port.slot >= PIN_GROUP_MOST_SLOTS {
        return;
    }
    let mut slot_counts = node.slot_counts_held();
    slot_counts[group_index] = slot_counts[group_index].max(slot_port.slot + 1);
    node.hold_slot_counts(&slot_counts);
}

/// Refuse `value` as the count of the pin group of node `node_index` named `input`, naming the
/// node and the link: a count that leaves out a slot a link reaches. Any other input, a count
/// taken off, and a count only links pending deletion are past, is taken.
pub(crate) fn refuse_a_slot_count_leaving_out_a_linked_slot(
    graph: &DiGraph<GraphNode, Link>,
    node_index: NodeIndex,
    input: &str,
    value: Option<&serde_json::Value>,
) -> crate::core::Result<()> {
    let Some(node) = graph.node_weight(node_index) else {
        return Ok(());
    };
    let Some(group) = node.pin_groups.iter().find(|group| group.name == input) else {
        return Ok(());
    };
    let Some(count) = value.and_then(serde_json::Value::as_u64) else {
        return Ok(());
    };
    match the_last_slot_its_standing_links_reach(graph, node_index, group) {
        Some(last) if count <= last as u64 => Err(crate::core::Error::Configuration(format!(
            "`{}` cannot hold {count} slots in `{input}`: a link reaches its slot {last}. To fix: \
             take out the links of each slot past {count} first",
            node.display_name
        ))),
        _ => Ok(()),
    }
}
