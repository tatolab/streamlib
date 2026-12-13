// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node's `studio` and a labeled group hold their color under `color`. A document saved
//! before the repository's American spelling holds it under `colour`, which opens under
//! `color`; a `color` the document already holds wins.

use serde_json::{Map, Value};

#[cfg(test)]
mod tests;

/// The key a node's `studio` and a group hold their color under.
const COLOR_KEY: &str = "color";

/// The British spelling of [`COLOR_KEY`] a document saved before the American spelling holds.
const COLOR_KEY_SAVED_IN_BRITISH_SPELLING: &str = "colour";

/// Move `node`'s `studio.colour` to `studio.color`; whether it held one.
pub(super) fn the_studio_color_of_a_node_spelled_color(node: &mut Map<String, Value>) -> bool {
    node.get_mut("studio")
        .and_then(Value::as_object_mut)
        .is_some_and(the_color_key_spelled_color)
}

/// Move each of a level's groups' `colour` to `color`; whether any held one.
pub(super) fn the_colors_of_the_levels_groups_spelled_color(
    level: &mut Map<String, Value>,
) -> bool {
    let Some(groups) = level.get_mut("groups").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut any_changed = false;
    for group in groups.iter_mut().filter_map(Value::as_object_mut) {
        any_changed |= the_color_key_spelled_color(group);
    }
    any_changed
}

fn the_color_key_spelled_color(fields: &mut Map<String, Value>) -> bool {
    let Some(color) = fields.remove(COLOR_KEY_SAVED_IN_BRITISH_SPELLING) else {
        return false;
    };
    fields.entry(COLOR_KEY).or_insert(color);
    true
}
