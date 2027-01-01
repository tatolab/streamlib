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
use crate::core::graph::input_values::{
    NodeAnInputValueIsSetOn, refuse_an_input_value_its_input_does_not_take,
};
use crate::core::nodes::NodeTypesOneProjectResolves;

/// The value `fragment_node` holds for `declared`, an Input of its own, as
/// [`the_value_set_on_an_input`] reads it; `None` where the Input's pin type does not take it.
pub(super) fn the_value_held_for_an_input<'node>(
    fragment_node: &'node GraphSnapshotNode,
    declared: &GraphInterfacePort,
) -> Option<&'node Value> {
    the_value_set_on_an_input(fragment_node, declared)
        .filter(|set| why_an_input_does_not_take(declared, set).is_none())
}

/// Why the pin type `declared` carries does not take `value`; `None` where it does, or where
/// `declared` carries no pin type yet.
fn why_an_input_does_not_take(declared: &GraphInterfacePort, value: &Value) -> Option<String> {
    declared
        .pin_type
        .as_ref()
        .and_then(|pin_type| pin_type.check_value(value).err())
        .map(|not_taken| format!("it is {value}, and the input takes {}", not_taken.takes))
}

/// The value stored on `fragment_node` for `declared`, whatever its type; `None` where it stores
/// none, or stores it for a setting its generator promotes under the same name.
fn the_value_set_on_an_input<'node>(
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
/// input of `running_nodes_inside` that Input feeds and that takes it: one that does not keeps
/// the value its node was stored with, and a warning says why. A node reference among them names
/// a node of the level `fragment_node` stands on, so it is renamed as `name_on_this_level` names
/// that level's nodes, whose running ones are `names_of_the_levels_running_nodes_cast`.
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
        let Some(held) = the_value_set_on_an_input(fragment_node, declared) else {
            continue;
        };
        if let Some(why) = why_an_input_does_not_take(declared, held) {
            tracing::warn!(
                "the value set on input `{}` of `{}` is not read, and the nodes inside keep \
                 their own: {why}",
                declared.port,
                fragment_node.name,
            );
            continue;
        }
        for fed in &declared.linked_ports {
            let node_fed = cast_or_as_written(&fed.node);
            let Some(node) = running_nodes_inside
                .iter_mut()
                .find(|node| cast_or_as_written(&node.name) == node_fed)
            else {
                continue;
            };
            let input_values_after_the_set = input_values_after_the_set(
                &node.input_values,
                &fed.port,
                fed.member.as_deref(),
                Some(held),
            );
            if let Err(refusal) = refuse_an_input_value_its_input_does_not_take(
                node_types,
                &NodeAnInputValueIsSetOn {
                    name: &node.name,
                    node_type: &node.node_type,
                    input_values_after_the_set: &input_values_after_the_set,
                },
                &fed.port,
                fed.member.as_deref(),
                Some(held),
            ) {
                tracing::warn!(
                    "the value set on input `{}` of `{}` does not reach `{}` inside it, which \
                     keeps its own: {}",
                    declared.port,
                    fragment_node.name,
                    node.name,
                    refusal.words
                );
                continue;
            }
            node.input_values = input_values_after_the_set;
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
