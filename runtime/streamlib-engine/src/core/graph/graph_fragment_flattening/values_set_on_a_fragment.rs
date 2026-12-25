// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The values a fragment holds for the Inputs it declares, handed to what those Inputs feed
//! inside it. No node runs for a fragment's Input, so each input it is linked to holds the value
//! in place of the one its node was stored with, and a link into the fragment's Input is read
//! before it, as on any node.

use std::collections::HashSet;

use serde_json::Value;
use streamlib_project_repository::input_values_after_the_set;

use super::{
    cast_or_as_written, config_keys_holding_a_node_reference_of,
    name_each_node_reference_its_schema_marks_on_this_level_by_its_path,
    the_settings_its_generator_promotes,
};
use crate::core::graph::graph_interface_resolution::{
    GraphInterfaceAsDrawn, GraphInterfacePort, GraphInterfacePortDirection,
};
use crate::core::graph::graph_snapshot::GraphSnapshotNode;
use crate::core::nodes::NodeTypesOneProjectResolves;

/// The value `fragment_node` holds for `declared`, an Input of its own; `None` where it holds
/// none, or holds it for a setting its generator promotes under the same name.
pub(super) fn the_value_held_for_an_input<'node>(
    fragment_node: &'node GraphSnapshotNode,
    declared: &GraphInterfacePort,
) -> Option<&'node Value> {
    let input = cast_or_as_written(&declared.port);
    let (_, held) = fragment_node
        .input_values
        .iter()
        .find(|(name, held)| cast_or_as_written(name) == input && !held.is_null())?;
    let is_a_promoted_setting = fragment_node.fragment.as_ref().is_some_and(|stored| {
        the_settings_its_generator_promotes(stored, &fragment_node.name)
            .iter()
            .any(|setting| cast_or_as_written(&setting.name) == input)
    });
    (!is_a_promoted_setting).then_some(held)
}

/// Hand each value `fragment_node` holds for an Input `interface_as_drawn` declares to every
/// input of `running_nodes_inside` that Input feeds. A node reference among them names a node
/// of the level `fragment_node` stands on, so it is renamed as `name_on_this_level` names that
/// level's nodes, whose running ones are `names_of_the_levels_running_nodes_cast`.
pub(super) fn hand_each_value_held_for_an_input_to_what_it_feeds(
    fragment_node: &GraphSnapshotNode,
    interface_as_drawn: &GraphInterfaceAsDrawn,
    running_nodes_inside: &mut [GraphSnapshotNode],
    node_types: &NodeTypesOneProjectResolves,
    names_of_the_levels_running_nodes_cast: &HashSet<String>,
    name_on_this_level: &impl Fn(&str) -> String,
) {
    for declared in interface_as_drawn.declared_ports() {
        if declared.direction != GraphInterfacePortDirection::Input {
            continue;
        }
        let Some(held) = the_value_held_for_an_input(fragment_node, declared) else {
            continue;
        };
        for fed in &declared.linked_ports {
            let node_fed = cast_or_as_written(&fed.node);
            let Some(node) = running_nodes_inside
                .iter_mut()
                .find(|node| cast_or_as_written(&node.name) == node_fed)
            else {
                continue;
            };
            node.input_values = input_values_after_the_set(
                &node.input_values,
                &fed.port,
                fed.member.as_deref(),
                Some(held),
            );
            if fed.member.is_none()
                && config_keys_holding_a_node_reference_of(node, node_types).contains(&fed.port)
            {
                name_each_node_reference_its_schema_marks_on_this_level_by_its_path(
                    &mut node.input_values,
                    std::slice::from_ref(&fed.port),
                    names_of_the_levels_running_nodes_cast,
                    name_on_this_level,
                );
            }
        }
    }
}
