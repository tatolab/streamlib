// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An input holding a node reference that named a `GetVariable`, drawn again as it was drawn.

use super::ConfigNamingAGet;
use crate::core::json_schema::GraphNodeOutput;

/// Draw again, on `node` as `graph` renders it, each input holding a node reference that named a
/// `GetVariable` as drawn and still holds the node it resolved to, as `config_naming_a_get`
/// records both; an input set since holds its own value.
pub(super) fn redraw_each_input_naming_a_get_the_node_still_holds_resolved(
    node: &mut GraphNodeOutput,
    config_naming_a_get: &ConfigNamingAGet,
) {
    for (input, drawn) in &config_naming_a_get.as_drawn {
        let resolved = config_naming_a_get.as_resolved.get(input);
        if resolved == Some(drawn)
            || !node.ports.inputs.iter().any(|port| &port.name == input)
            || node.input_values.get(input) != resolved
        {
            continue;
        }
        node.input_values.insert(input.clone(), drawn.clone());
    }
}
