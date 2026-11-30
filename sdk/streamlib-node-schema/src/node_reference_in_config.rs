// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A config value naming another node of the same graph: the reference edge's
//! one spelling in a config, `{"node": "<name>"}`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::descriptors::PortDescriptor;
use crate::pin_type::{DeclaredPinType, PinType};

/// The key of the object a node reference is written as.
pub const NODE_REFERENCE_NODE_KEY: &str = "node";

/// A config value naming another node of the graph, of any type.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeReferenceInConfig {
    /// The referenced node's name, as `add` gave it.
    pub node: String,
}

/// One config key holding a node reference: an input declaring a `NodeReference` or a
/// `Connection`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigKeyHoldingANodeReference {
    /// The config key.
    pub config_key: String,
    /// The import path of the type the referenced node must be, as the input's
    /// `NodeReference` names it; `None` takes a node of any type.
    pub referenced_node_type_import_path: Option<String>,
    /// Whether one node at most may name a given node under this key, as one
    /// send node at most writes a track.
    pub one_referrer_per_referenced_node: bool,
}

/// Every input among `inputs` that holds a node reference, in their order: each one declaring
/// exactly a `NodeReference`, read as a config key of its name, and each one declaring exactly a
/// `Connection`, which holds the node its wire brings once the wire is lowered, of any node type
/// since the wire's connection type judged it. Such an input takes nothing but a reference or no
/// value.
pub fn inputs_holding_a_node_reference<'input>(
    inputs: impl IntoIterator<Item = &'input PortDescriptor>,
) -> Vec<ConfigKeyHoldingANodeReference> {
    inputs
        .into_iter()
        .filter_map(|input| {
            let DeclaredPinType::Is { pin_type } = input.declared_pin()?.pin_type else {
                return None;
            };
            let (referenced_node_type_import_path, one_referrer_per_referenced_node) =
                match pin_type {
                    PinType::NodeReference {
                        referenced_node_type,
                        one_referrer_per_referenced_node,
                    } => (
                        referenced_node_type.map(|node_type| node_type.as_str().to_string()),
                        one_referrer_per_referenced_node,
                    ),
                    PinType::Connection {
                        one_referrer_per_referenced_node,
                        ..
                    } => (None, one_referrer_per_referenced_node),
                    _ => return None,
                };
            Some(ConfigKeyHoldingANodeReference {
                config_key: input.name.clone(),
                referenced_node_type_import_path,
                one_referrer_per_referenced_node,
            })
        })
        .collect()
}

/// The name a config value written as a node reference names, `None` when the
/// value is not `{"node": "<name>"}`.
pub fn node_name_a_config_value_references(config_value: &Value) -> Option<&str> {
    let object = config_value.as_object()?;
    if object.len() != 1 {
        return None;
    }
    object.get(NODE_REFERENCE_NODE_KEY)?.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_round_trips_as_the_node_object() {
        let reference = NodeReferenceInConfig {
            node: "cloudflare".to_string(),
        };
        let written = serde_json::to_value(&reference).unwrap();
        assert_eq!(written, serde_json::json!({"node": "cloudflare"}));
        let read: NodeReferenceInConfig = serde_json::from_value(written).unwrap();
        assert_eq!(read, reference);
    }

    #[test]
    fn only_the_node_object_reads_as_a_reference() {
        assert_eq!(
            node_name_a_config_value_references(&serde_json::json!({"node": "a"})),
            Some("a")
        );
        for not_a_reference in [
            serde_json::json!("a"),
            serde_json::json!({"node": 1}),
            serde_json::json!({"node": "a", "port": "b"}),
        ] {
            assert_eq!(node_name_a_config_value_references(&not_a_reference), None);
        }
    }
}
