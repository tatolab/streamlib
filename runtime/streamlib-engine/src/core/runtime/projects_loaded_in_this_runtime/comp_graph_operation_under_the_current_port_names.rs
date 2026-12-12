// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A graph operation as a stream applies it: each input value and link end it names under the
//! current name of the port its node type declares, so an older edit, or a caller, naming a port
//! by a name it had reaches the port, and what is applied, answered and recorded holds the name
//! it has now; each value it sets is in the form its input's type takes now.

use streamlib_project_repository::{
    CompGraphDocumentLink, CompGraphDocumentLinkEnd, CompGraphDocumentNode, CompGraphOperation,
};
use uuid::Uuid;

use crate::core::PortDirection;
use crate::core::descriptors::NodeClassImportPath;
use crate::core::graph::GraphNodePorts;
use crate::core::runtime::LoadedProjectInThisRuntime;

impl LoadedProjectInThisRuntime {
    /// `graph_operation` with each input value and link end it names under the current name of
    /// its port, as this stream's graph holds each node and resolves the type of a node it adds.
    pub(super) fn the_operation_under_the_current_port_names(
        &self,
        graph_operation: CompGraphOperation,
    ) -> CompGraphOperation {
        let node_added = match &graph_operation {
            CompGraphOperation::AddNode { node, .. } => NodeClassImportPath::new(&node.node_type)
                .ok()
                .and_then(|node_type| {
                    self.node_types_this_project_resolves()
                        .port_info(&node_type)
                })
                .map(|ports| (node.id, ports)),
            _ => None,
        };
        self.compiler.scope_reading(|graph| {
            the_operation_under_the_current_port_names(graph_operation, |node| match &node_added {
                Some((added, ports)) if *added == node => Some(ports.clone()),
                _ => graph.node_by_uuid(node).map(|held| held.ports.clone()),
            })
        })
    }

    /// The node an add places, and the links it brings, each under the current port names, its
    /// own type read as this stream resolves it now: once an add has described a type the
    /// stream did not resolve before, its values and links are renamed by what it declares.
    pub(super) fn the_added_node_under_the_current_port_names(
        &self,
        node: CompGraphDocumentNode,
        links: Vec<CompGraphDocumentLink>,
    ) -> (CompGraphDocumentNode, Vec<CompGraphDocumentLink>) {
        let added = node.id;
        let ports_of_the_added =
            NodeClassImportPath::new(&node.node_type)
                .ok()
                .and_then(|node_type| {
                    self.node_types_this_project_resolves()
                        .port_info(&node_type)
                });
        self.compiler.scope_reading(|graph| {
            the_added_node_under_the_current_port_names(node, links, |node| {
                if node == added {
                    ports_of_the_added.clone()
                } else {
                    graph.node_by_uuid(node).map(|held| held.ports.clone())
                }
            })
        })
    }
}

/// `node` and the `links` it brings with each input value and link end under the current name
/// of its port, each node's ports as `ports_of` answers them by its UUID.
fn the_added_node_under_the_current_port_names(
    mut node: CompGraphDocumentNode,
    links: Vec<CompGraphDocumentLink>,
    ports_of: impl Fn(Uuid) -> Option<GraphNodePorts>,
) -> (CompGraphDocumentNode, Vec<CompGraphDocumentLink>) {
    if let Some(ports) = ports_of(node.id) {
        node.input_values =
            ports.input_values_under_the_current_names(std::mem::take(&mut node.input_values));
    }
    let links = links
        .into_iter()
        .map(|link| the_link_under_the_current_port_names(link, &ports_of))
        .collect();
    (node, links)
}

/// `link` with each end under the current name of its port, each node's ports as `ports_of`
/// answers them by its UUID.
fn the_link_under_the_current_port_names(
    link: CompGraphDocumentLink,
    ports_of: &impl Fn(Uuid) -> Option<GraphNodePorts>,
) -> CompGraphDocumentLink {
    let current_name =
        |end: CompGraphDocumentLinkEnd, direction: PortDirection| CompGraphDocumentLinkEnd {
            port: the_current_name(ports_of, end.node, end.port, direction),
            node: end.node,
            member: end.member,
        };
    CompGraphDocumentLink {
        source: current_name(link.source, PortDirection::Output),
        target: current_name(link.target, PortDirection::Input),
    }
}

/// The current name of the `direction` port of node `node` that `name` finds, each node's ports
/// as `ports_of` answers them; `name` as given when nothing answers or no port is found.
fn the_current_name(
    ports_of: &impl Fn(Uuid) -> Option<GraphNodePorts>,
    node: Uuid,
    name: String,
    direction: PortDirection,
) -> String {
    ports_of(node)
        .and_then(|ports| ports.current_name(direction, &name).map(str::to_string))
        .unwrap_or(name)
}

/// `value`, set on the input `input` of node `node`, in the form the input's type takes now, the
/// node's ports as `ports_of` answers them by its UUID; as given when nothing answers.
fn the_value_in_the_form_it_takes_now(
    ports_of: &impl Fn(Uuid) -> Option<GraphNodePorts>,
    node: Uuid,
    input: &str,
    value: Option<serde_json::Value>,
) -> Option<serde_json::Value> {
    let value = value?;
    match ports_of(node) {
        Some(ports) => ports.input_value_in_the_form_it_takes_now(input, value),
        None => Some(value),
    }
}

/// `graph_operation` with each input value and link end it names under the current name of its
/// port, each node's ports as `ports_of` answers them by its UUID; a name on a node `ports_of`
/// does not answer, or that finds no port, is left as given.
pub(crate) fn the_operation_under_the_current_port_names(
    graph_operation: CompGraphOperation,
    ports_of: impl Fn(Uuid) -> Option<GraphNodePorts>,
) -> CompGraphOperation {
    let current_name = |node: Uuid, name: String, direction: PortDirection| {
        the_current_name(&ports_of, node, name, direction)
    };
    let current_link = |link| the_link_under_the_current_port_names(link, &ports_of);
    match graph_operation {
        CompGraphOperation::AddNode { node, links } => {
            let (node, links) = the_added_node_under_the_current_port_names(node, links, &ports_of);
            CompGraphOperation::AddNode { node, links }
        }
        CompGraphOperation::Connect { link } => CompGraphOperation::Connect {
            link: current_link(link),
        },
        CompGraphOperation::Disconnect { link } => CompGraphOperation::Disconnect {
            link: current_link(link),
        },
        CompGraphOperation::SetNodeInputValue {
            node,
            input,
            member: None,
            from,
            to,
        } => {
            let input = current_name(node, input, PortDirection::Input);
            CompGraphOperation::SetNodeInputValue {
                from: the_value_in_the_form_it_takes_now(&ports_of, node, &input, from),
                to: the_value_in_the_form_it_takes_now(&ports_of, node, &input, to),
                input,
                node,
                member: None,
            }
        }
        CompGraphOperation::SetNodeInputValue {
            node,
            input,
            member,
            from,
            to,
        } => CompGraphOperation::SetNodeInputValue {
            input: current_name(node, input, PortDirection::Input),
            node,
            member,
            from,
            to,
        },
        other => other,
    }
}
