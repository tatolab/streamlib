// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A port a node type renamed, met under a name it had: in a request, which is then made and
//! answered under the current name, and in a comp document a transaction edits, whose values
//! and links under a former name move to the current one in the same commit, so the next save
//! holds only current names.

use streamlib::sdk::error::PortDirection;
use streamlib::sdk::graph::GraphNodePorts;

use super::*;

/// The current name of the port `name` names in `direction` on a node of `node_type`, as
/// `project_runtime_operations` resolves the type: the port's own name, also when `name` is one it had;
/// `name` as it is when it is current, finds no port, or no type is known.
pub(crate) fn the_current_name_of_a_port(
    name: String,
    direction: PortDirection,
    node_type: Option<String>,
    project_runtime_operations: &dyn RuntimeOperations,
) -> String {
    node_type
        .and_then(|node_type| project_runtime_operations.the_ports_a_node_type_declares(&node_type))
        .and_then(|ports| ports.current_name(direction, &name).map(str::to_string))
        .unwrap_or(name)
}

/// The current name of the port `name` names in `direction` on the node `node` names, by UUID
/// or by the `as` of an earlier add in `node_by_label`, as `staged_graph` holds it and
/// `project_runtime_operations` resolves its type.
fn the_current_name_of_a_port_of_the_node(
    node: &str,
    name: String,
    direction: PortDirection,
    staged_graph: &CompGraphDocument,
    node_by_label: &HashMap<String, Uuid>,
    project_runtime_operations: &dyn RuntimeOperations,
) -> String {
    the_current_name_of_a_port(
        name,
        direction,
        node_by_label
            .get(node)
            .copied()
            .or_else(|| Uuid::parse_str(node).ok())
            .and_then(|node| staged_graph.node(node).ok())
            .map(|node| node.node_type),
        project_runtime_operations,
    )
}

/// The ends `source` and `target` of a link, each under the current name of its port, as
/// [`the_request_under_the_current_port_names`] names them.
pub(super) fn the_link_ends_under_their_current_port_names(
    source: CompGraphActionLinkEnd,
    target: CompGraphActionLinkEnd,
    staged_graph: &CompGraphDocument,
    node_by_label: &HashMap<String, Uuid>,
    project_runtime_operations: &dyn RuntimeOperations,
) -> (CompGraphActionLinkEnd, CompGraphActionLinkEnd) {
    let current_end =
        |end: CompGraphActionLinkEnd, direction: PortDirection| CompGraphActionLinkEnd {
            port: the_current_name_of_a_port_of_the_node(
                &end.node,
                end.port,
                direction,
                staged_graph,
                node_by_label,
                project_runtime_operations,
            ),
            node: end.node,
            member: end.member,
        };
    (
        current_end(source, PortDirection::Output),
        current_end(target, PortDirection::Input),
    )
}

/// `request` with each input and link end it names under the current name of its port, each
/// node, by UUID or by the `as` of an earlier add in `node_by_label`, as `staged_graph` holds it
/// and `project_runtime_operations` resolves its type. A name that is current, or finds no port, is left
/// as the caller sent it, for the request's own refusal to name.
pub(super) fn the_request_under_the_current_port_names(
    request: CompGraphAction,
    staged_graph: &CompGraphDocument,
    node_by_label: &HashMap<String, Uuid>,
    project_runtime_operations: &dyn RuntimeOperations,
) -> CompGraphAction {
    let current_name = |node: &str, name: String, direction: PortDirection| -> String {
        the_current_name_of_a_port_of_the_node(
            node,
            name,
            direction,
            staged_graph,
            node_by_label,
            project_runtime_operations,
        )
    };
    match request {
        CompGraphAction::SetNodeInputValue {
            comp: the_comp,
            level,
            node,
            input,
            member,
            value,
        } => CompGraphAction::SetNodeInputValue {
            input: current_name(&node, input, PortDirection::Input),
            comp: the_comp,
            level,
            node,
            member,
            value,
        },
        CompGraphAction::Connect {
            comp: the_comp,
            level,
            source,
            target,
        } => {
            let (source, target) = the_link_ends_under_their_current_port_names(
                source,
                target,
                staged_graph,
                node_by_label,
                project_runtime_operations,
            );
            CompGraphAction::Connect {
                source,
                target,
                comp: the_comp,
                level,
            }
        }
        CompGraphAction::Disconnect {
            comp: the_comp,
            level,
            source,
            target,
        } => {
            let (source, target) = the_link_ends_under_their_current_port_names(
                source,
                target,
                staged_graph,
                node_by_label,
                project_runtime_operations,
            );
            CompGraphAction::Disconnect {
                source,
                target,
                comp: the_comp,
                level,
            }
        }
        other => other,
    }
}

/// The operations that move each value and link end `document` holds under a name a port had
/// to the port's current name, as `project_runtime_operations` resolves each node's type.
///
/// An input holding values under several of its names reads the one the engine's one order
/// reads ([`GraphNodePorts::inputs_holding_a_value_under_a_name_they_had`]): each of those
/// values is taken off, in that order, and the current name set to the one read. A link under a
/// name a port had is taken out, with every other link that names the same ports, and the link
/// between the current names put back once.
///
/// A running project holds each value and link once, under the current names, and an undo or a
/// redo applies these to it too, last first for an undo; in both orders the input ends reading
/// what it read before, and the ports end joined by one link, as a link the running project
/// already holds is not connected again and a disconnect under a name a port had of a link it
/// does not hold leaves it as it is.
fn the_operations_moving_each_former_port_name(
    document: &CompGraphDocument,
    project_runtime_operations: &dyn RuntimeOperations,
) -> Vec<CompGraphOperation> {
    let nodes = document.nodes();
    let ports_of_each_node: HashMap<Uuid, GraphNodePorts> = nodes
        .iter()
        .filter_map(|node| {
            project_runtime_operations
                .the_ports_a_node_type_declares(&node.node_type)
                .map(|ports| (node.id, ports))
        })
        .collect();
    let mut moves = Vec::new();
    for node in &nodes {
        let Some(ports) = ports_of_each_node.get(&node.id) else {
            continue;
        };
        for moved in ports.inputs_holding_a_value_under_a_name_they_had(|name| {
            node.input_values.contains_key(name)
        }) {
            for name in moved.names_held() {
                moves.push(CompGraphOperation::SetNodeInputValue {
                    node: node.id,
                    input: name.clone(),
                    member: None,
                    from: node.input_values.get(name).cloned(),
                    to: None,
                });
            }
            moves.push(CompGraphOperation::SetNodeInputValue {
                node: node.id,
                input: moved.current_name,
                member: None,
                from: None,
                to: node.input_values.get(&moved.name_read).cloned(),
            });
        }
    }
    let current_end =
        |end: &CompGraphDocumentLinkEnd, direction: PortDirection| CompGraphDocumentLinkEnd {
            node: end.node,
            port: ports_of_each_node
                .get(&end.node)
                .and_then(|ports| ports.current_name(direction, &end.port))
                .unwrap_or(&end.port)
                .to_string(),
            member: end.member.clone(),
        };
    let links = document.links();
    let mut links_under_former_names_of_each_link: Vec<(
        CompGraphDocumentLink,
        Vec<CompGraphDocumentLink>,
    )> = Vec::new();
    for link in &links {
        let moved = CompGraphDocumentLink {
            source: current_end(&link.source, PortDirection::Output),
            target: current_end(&link.target, PortDirection::Input),
        };
        if moved == *link {
            continue;
        }
        match links_under_former_names_of_each_link
            .iter_mut()
            .find(|(held, _)| *held == moved)
        {
            Some((_, under_former_names)) => under_former_names.push(link.clone()),
            None => links_under_former_names_of_each_link.push((moved, vec![link.clone()])),
        }
    }
    for (moved, under_former_names) in links_under_former_names_of_each_link {
        if links.contains(&moved) {
            moves.push(CompGraphOperation::Disconnect {
                link: moved.clone(),
            });
        }
        for link in under_former_names {
            moves.push(CompGraphOperation::Disconnect { link });
        }
        moves.push(CompGraphOperation::Connect { link: moved });
    }
    moves
}

/// Move each value and link end `document`, the graph document of the comp `comp_asset`,
/// holds under a name a port had to the port's current name, as `project_runtime_operations` resolves
/// each node's type, recording each move in `moved`; answers whether anything moved.
pub(super) fn move_each_former_port_name(
    comp_asset: Uuid,
    document: &mut CompGraphDocument,
    project_runtime_operations: &dyn RuntimeOperations,
    moved: &mut Vec<ProjectOperation>,
) -> Result<bool, GraphTransactionRefusal> {
    let moves = the_operations_moving_each_former_port_name(document, project_runtime_operations);
    let anything_moved = !moves.is_empty();
    for graph_operation in moves {
        document
            .apply(&graph_operation)
            .map_err(GraphTransactionRefusal::of_the_whole_transaction)?;
        moved.push(ProjectOperation::CompGraph(GraphOperationOnAComp {
            comp: comp_asset,
            graph_operation,
        }));
    }
    Ok(anything_moved)
}

/// The graph document of each comp of the project that a comp of `comps` places, at any
/// depth, and that `projects` does not hold itself, with each former port name moved, by project
/// asset: those a request can reach at a placed comp's level. Each is resolved by the loaded
/// comp that places it, the one whose node types its nodes run as, and only a document
/// something moved in is staged; each move is recorded in `moved`.
pub(super) fn the_placed_comps_with_each_former_port_name_moved(
    the_comps: &BTreeMap<String, ProjectATransactionEdits>,
    project_repository: &ProjectRepository,
    moved: &mut Vec<ProjectOperation>,
) -> Result<BTreeMap<Uuid, CompGraphDocument>, GraphTransactionRefusal> {
    let held_by_the_transaction: BTreeSet<Uuid> = the_comps
        .values()
        .map(|held| held.project_location.comp_asset)
        .collect();
    let mut reached: BTreeSet<Uuid> = held_by_the_transaction.clone();
    let mut staged = BTreeMap::new();
    for held in the_comps.values() {
        let mut placed_to_visit: Vec<Uuid> =
            comp_assets_of_the_project_a_graph_document_places(&held.staged_graph.to_value())
                .into_iter()
                .collect();
        while let Some(placed_comp) = placed_to_visit.pop() {
            if !reached.insert(placed_comp) {
                continue;
            }
            let mut placed_graph = project_repository.comp_graph_document(placed_comp)?;
            placed_to_visit.extend(comp_assets_of_the_project_a_graph_document_places(
                &placed_graph.to_value(),
            ));
            if move_each_former_port_name(
                placed_comp,
                &mut placed_graph,
                held.project_runtime_operations.as_ref(),
                moved,
            )? {
                staged.insert(placed_comp, placed_graph);
            }
        }
    }
    Ok(staged)
}
