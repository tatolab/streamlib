// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use streamlib_project_repository::NodeNotRead;

/// The node `node` names: its UUID, or the `as` of a node an earlier add of the transaction
/// adds, in `node_by_label`.
fn the_node_named(
    node: &str,
    node_by_label: &HashMap<String, Uuid>,
) -> Result<Uuid, GraphRequestRefusal> {
    node_by_label
        .get(node)
        .copied()
        .or_else(|| Uuid::parse_str(node).ok())
        .ok_or_else(|| {
            GraphRequestRefusal::of_a_node_not_found(
                node,
                format!(
                    "`{node}` is neither a node's UUID nor the `as` of a node an earlier \
                     `add_node` of this transaction adds"
                ),
            )
        })
}

/// The UUID of the node a `connect`'s end names, read as a transaction's `connect` reads one
/// with no earlier `add_node` to name: refused, as `connect` refuses it, when it is no UUID.
pub(crate) fn the_node_a_connects_end_names(node: &str) -> Result<Uuid, GraphRequestRefusal> {
    the_node_named(node, &HashMap::new())
}

/// The link from `source` to `target`, each node as [`the_node_named`] reads it.
pub(super) fn the_link_named(
    source: &CompGraphActionLinkEnd,
    target: &CompGraphActionLinkEnd,
    node_by_label: &HashMap<String, Uuid>,
) -> Result<CompGraphDocumentLink, GraphRequestRefusal> {
    Ok(CompGraphDocumentLink {
        source: CompGraphDocumentLinkEnd {
            node: the_node_named(&source.node, node_by_label)?,
            port: source.port.clone(),
            member: source.member.clone(),
        },
        target: CompGraphDocumentLinkEnd {
            node: the_node_named(&target.node, node_by_label)?,
            port: target.port.clone(),
            member: target.member.clone(),
        },
    })
}

/// What a `connect` asks of a graph: the link it names, made as it is, or a node of its own
/// added on that link and carrying it, and why the node is added.
pub(crate) enum WhatAConnectAsks {
    /// The link, made as it is.
    Link(CompGraphDocumentLink),
    /// A node added on the link, carrying it through the node's input and output.
    ThroughANode {
        /// The addition of the node, with both links through it.
        operation: Box<CompGraphOperation>,
        /// The link the `connect` named, from its output to its input.
        original_link: CompGraphDocumentLink,
        /// Why the node is added.
        because: GraphTransactionNodeInsertedBecause,
    },
}

impl WhatAConnectAsks {
    /// The operation the graph is asked to make.
    pub(super) fn into_the_operation(self) -> CompGraphOperation {
        match self {
            Self::Link(link) => CompGraphOperation::Connect { link },
            Self::ThroughANode { operation, .. } => *operation,
        }
    }
}

/// What a connect from `source` to `target` asks of the graph `staged_graph` holds: the link
/// between them, as it is when `staged_graph` already holds it; when it closes a loop of
/// function nodes no `PreviousValue` node is in, a `PreviousValue` node added on it; and when its
/// two ends' pin types connect only through a built-in conversion, as `convert_node_a_link_needs`
/// judges it, that convert node added on it. A link `refuse_a_link_judged_before_commit` refuses
/// is refused, a loop-closing one among them, though no conversion is added on that.
pub(super) fn the_operation_a_connect_asks(
    source: &CompGraphActionLinkEnd,
    target: &CompGraphActionLinkEnd,
    staged_graph: &CompGraphDocument,
    node_by_label: &HashMap<String, Uuid>,
    function_nodes_of_the_running_project: &FunctionNodesOfTheRunningProject<'_>,
    convert_node_a_link_needs: &ConvertNodeALinkOfTheRunningProjectNeeds<'_>,
    refuse_a_link_judged_before_commit: &RefusalOfALinkJudgedBeforeCommit<'_>,
) -> Result<WhatAConnectAsks, GraphRequestRefusal> {
    let link = the_link_named(source, target, node_by_label)?;
    if staged_graph.links().contains(&link) {
        return Ok(WhatAConnectAsks::Link(link));
    }
    if the_link_closes_a_loop_of_function_nodes_no_previous_value_node_is_in(
        staged_graph,
        &link,
        function_nodes_of_the_running_project,
    )? {
        refuse_a_link_judged_before_commit(&link)?;
        return Ok(the_previous_value_node_added_on_the_link(
            staged_graph,
            link,
        ));
    }
    Ok(match convert_node_a_link_needs(&link)? {
        Some(convert_node) => the_convert_node_added_on_the_link(staged_graph, link, &convert_node),
        None => WhatAConnectAsks::Link(link),
    })
}

/// Refuse a connect of `link` when `graph` already holds it.
pub(super) fn refuse_a_link_the_graph_already_holds(
    graph: &CompGraphDocument,
    link: &CompGraphDocumentLink,
) -> Result<(), GraphRequestRefusal> {
    if graph.links().contains(link) {
        return Err(format!(
            "the graph already links {}/{} -> {}/{}",
            link.source.node, link.source.port, link.target.node, link.target.port
        )
        .into());
    }
    Ok(())
}

/// The operation `request` asks of the graph `staged_graph` holds, with everything its inverse
/// needs read from it; an added node takes a new UUID, recorded under its `as` when it has one,
/// and a node a `connect` adds on its link is recorded in `node_inserted_because` with why.
pub(super) fn graph_operation_for_the_request(
    request: CompGraphAction,
    staged_graph: &CompGraphDocument,
    node_by_label: &mut HashMap<String, Uuid>,
    what_the_request_reads: &WhatAGraphRequestReadsOfItsCompAndProject<'_>,
    placed_comp_a_collapse_saves: &mut Option<PlacedCompACollapseSaves>,
    node_inserted_because: &mut Option<GraphTransactionNodeInsertedBecause>,
) -> Result<CompGraphOperation, GraphRequestRefusal> {
    let WhatAGraphRequestReadsOfItsCompAndProject {
        run_the_graph_generator,
        place_the_imported_project,
        document_of_a_placed_comp,
        pin_type_of_an_output_port,
        function_nodes_of_the_running_project,
        convert_node_a_link_needs,
        refuse_a_link_judged_before_commit,
    } = what_the_request_reads;
    let label_the_node = |label: Option<String>,
                          node: Uuid,
                          node_by_label: &mut HashMap<String, Uuid>|
     -> Result<(), String> {
        match label {
            Some(label) if node_by_label.insert(label.clone(), node).is_some() => Err(format!(
                "two operations of this transaction both name a node `as` `{label}`"
            )),
            _ => Ok(()),
        }
    };
    match request {
        CompGraphAction::ImportGraphGenerator {
            generator,
            name,
            label,
            ..
        } => {
            let mut placed = the_fragment_node_a_run_places(
                run_the_graph_generator,
                &generator,
                name.as_deref(),
                &Map::new(),
            )?;
            // A re-import runs again with the settings the node it refreshes holds: which node
            // that is, the run's name answers.
            if let Some(held) = staged_graph.node_named(&placed.name)
                && held.fragment.is_some()
                && held.input_values != placed.input_values
            {
                placed = the_fragment_node_a_run_places(
                    run_the_graph_generator,
                    &generator,
                    Some(&placed.name),
                    &held.input_values,
                )?;
            }
            let operation = match staged_graph.node_named(&placed.name) {
                None => {
                    let node = Uuid::new_v4();
                    let fragment = fragment_with_each_node_uuid_kept_by_its_name(
                        &placed.fragment,
                        None,
                        &mut Uuid::new_v4,
                    )?;
                    label_the_node(label, node, node_by_label)?;
                    CompGraphOperation::AddNode {
                        node: CompGraphDocumentNode {
                            id: node,
                            name: placed.name,
                            node_type: placed.generator,
                            input_values: placed.input_values,
                            exposed_config_fields: Vec::new(),
                            studio: Default::default(),
                            fragment: Some(Box::new(fragment)),
                        },
                        links: Vec::new(),
                    }
                }
                Some(
                    held @ CompGraphDocumentNode {
                        fragment: Some(_), ..
                    },
                ) => {
                    label_the_node(label, held.id, node_by_label)?;
                    the_refresh_of_a_fragment_node_by_a_run(held, placed)?
                }
                Some(CompGraphDocumentNode { id, node_type, .. }) => {
                    return Err(format!(
                        "node {id} `{}` is a `{node_type}`, no fragment, so no graph \
                         generator's run refreshes it; give the import another `name`",
                        placed.name
                    )
                    .into());
                }
            };
            Ok(operation)
        }
        CompGraphAction::AddNode {
            node_type,
            name,
            studio,
            label,
            ..
        } => {
            let node = Uuid::new_v4();
            label_the_node(label, node, node_by_label)?;
            let input_values = config_holding_the_default_name_of_a_graph_port_or_variable(
                &node_type,
                Map::new(),
                staged_graph,
            );
            Ok(CompGraphOperation::AddNode {
                node: CompGraphDocumentNode {
                    id: node,
                    name: name.unwrap_or_default(),
                    node_type,
                    input_values,
                    exposed_config_fields: Vec::new(),
                    studio: studio
                        .map(CompGraphNodeStudioFields::from_a_callers_studio)
                        .transpose()?
                        .map(Box::new)
                        .unwrap_or_default(),
                    fragment: None,
                },
                links: Vec::new(),
            })
        }
        CompGraphAction::RemoveNode { node, .. } => {
            let node = the_node_named(&node, node_by_label)?;
            Ok(CompGraphOperation::RemoveNode {
                node: the_node_the_document_holds(staged_graph, node)?,
                links: staged_graph.links_touching(node),
            })
        }
        CompGraphAction::Connect { source, target, .. } => {
            let asked = the_operation_a_connect_asks(
                &source,
                &target,
                staged_graph,
                node_by_label,
                function_nodes_of_the_running_project,
                convert_node_a_link_needs,
                refuse_a_link_judged_before_commit,
            )?;
            if let WhatAConnectAsks::ThroughANode { because, .. } = &asked {
                *node_inserted_because = Some(*because);
            }
            Ok(asked.into_the_operation())
        }
        CompGraphAction::Disconnect { source, target, .. } => {
            Ok(CompGraphOperation::Disconnect {
                link: the_link_named(&source, &target, node_by_label)?,
            })
        }
        CompGraphAction::SetNodeInputValue {
            node,
            input,
            member,
            value,
            ..
        } => {
            let node = the_node_named(&node, node_by_label)?;
            let held = the_node_the_document_holds(staged_graph, node)?;
            if held.node_type != COMP_NODE_TYPE
                && a_setting_its_generator_promotes(&held, &input)
            {
                return the_refresh_of_a_generated_fragment_with_one_setting_set(
                    held,
                    input,
                    member,
                    value,
                    run_the_graph_generator,
                );
            }
            if let Some(to) = the_input_values_of_a_get_choosing_a_variable(
                &held,
                &input,
                member.as_deref(),
                value.as_ref(),
                staged_graph,
            ) {
                return Ok(CompGraphOperation::SetNodeConfig {
                    node: held.id,
                    from: Value::Object(held.input_values),
                    to: Value::Object(to),
                });
            }
            Ok(CompGraphOperation::set_node_input_value_of(
                &held, input, member, value,
            ))
        }
        CompGraphAction::RenameNode { node, name, .. } => {
            let node = the_node_named(&node, node_by_label)?;
            Ok(CompGraphOperation::RenameNode {
                node,
                from: the_node_the_document_holds(staged_graph, node)?.name,
                to: name,
            })
        }
        CompGraphAction::SetStudioFields { node, studio, .. } => {
            let node = the_node_named(&node, node_by_label)?;
            Ok(CompGraphOperation::SetStudioFields {
                node,
                from: the_node_the_document_holds(staged_graph, node)?.studio,
                to: Box::new(CompGraphNodeStudioFields::from_a_callers_studio(studio)?),
            })
        }
        CompGraphAction::AddGroup {
            title,
            description,
            color,
            nodes,
            ..
        } => {
            if title.is_empty() {
                return Err("a group needs a `title`".to_owned().into());
            }
            let nodes = nodes
                .iter()
                .map(|node| the_node_named(node, node_by_label))
                .collect::<Result<Vec<Uuid>, GraphRequestRefusal>>()?;
            Ok(CompGraphOperation::AddGroup {
                group: CompGraphDocumentGroup {
                    id: Uuid::new_v4(),
                    fields: CompGraphGroupFields {
                        title,
                        description: description.unwrap_or_default(),
                        color: color.unwrap_or_default(),
                    },
                },
                nodes,
            })
        }
        CompGraphAction::SetGroupFields {
            group,
            title,
            description,
            color,
            ..
        } => {
            let from = staged_graph.group(the_group_named(&group)?)?;
            if title.as_deref() == Some("") {
                return Err("a group needs a `title`".to_owned().into());
            }
            let to = CompGraphGroupFields {
                title: title.unwrap_or_else(|| from.fields.title.clone()),
                description: description.unwrap_or_else(|| from.fields.description.clone()),
                color: color.unwrap_or_else(|| from.fields.color.clone()),
            };
            Ok(CompGraphOperation::SetGroupFields {
                group: from.id,
                from: from.fields,
                to,
            })
        }
        CompGraphAction::UseDependencyComp {
            project,
            dependency_comp: dependency_project,
            name,
            label,
            ..
        } => {
            let project = Uuid::parse_str(&project)
                .map_err(|_| format!("`{project}` is no project's UUID"))?;
            let dependency_project = Uuid::parse_str(&dependency_project)
                .map_err(|_| format!("`{dependency_project}` is no comp asset's UUID"))?;
            let held_comp = json!({
                "asset": dependency_project.to_string(),
                "from": project.to_string(),
            });
            let input_values = Map::from_iter([(
                COMP_NODE_HELD_COMP_CONFIG_KEY.to_owned(),
                held_comp.clone(),
            )]);
            let node = Uuid::new_v4();
            let (fragment, comp_name) = place_the_imported_project(node, &held_comp)?;
            let name = name.unwrap_or(comp_name);
            let name = streamlib::sdk::graph::cast_exposed_name_to_url_safe(&name)
                .map_err(|casts_to_nothing| {
                    format!("the fragment name `{name}` names nothing: {casts_to_nothing}")
                })?
                .into_owned();
            if let Some(held) = staged_graph.node_named(&name) {
                return Err(if held.node_type == COMP_NODE_TYPE
                    && held.input_values == input_values
                {
                    format!(
                        "node {} `{name}` already places this comp, and follows its import's \
                         folder as it is on disk, so there is nothing to place again",
                        held.id
                    )
                } else {
                    format!(
                        "node {} `{name}` is a `{}`; give the project another `name`",
                        held.id, held.node_type
                    )
                }
                .into());
            }
            label_the_node(label, node, node_by_label)?;
            Ok(CompGraphOperation::AddNode {
                node: CompGraphDocumentNode {
                    id: node,
                    name,
                    node_type: COMP_NODE_TYPE.to_owned(),
                    input_values,
                    exposed_config_fields: Vec::new(),
                    studio: Default::default(),
                    fragment: Some(Box::new(fragment)),
                },
                links: Vec::new(),
            })
        }
        CompGraphAction::AddNote {
            text,
            position,
            size,
            ..
        } => Ok(CompGraphOperation::AddNote {
            note: CompGraphDocumentNote {
                id: Uuid::new_v4(),
                fields: CompGraphNoteFields {
                    text,
                    position,
                    size,
                },
            },
        }),
        CompGraphAction::SetNoteFields {
            note,
            text,
            position,
            size,
            ..
        } => {
            let from = staged_graph.note(the_note_named(&note)?)?;
            let to = CompGraphNoteFields {
                text: text.unwrap_or_else(|| from.fields.text.clone()),
                position: position.unwrap_or_else(|| from.fields.position.clone()),
                size: size.unwrap_or_else(|| from.fields.size.clone()),
            };
            Ok(CompGraphOperation::SetNoteFields {
                note: from.id,
                from: from.fields,
                to,
            })
        }
        CompGraphAction::EditNodeContents { .. } => Err(
            "an `edit_node_contents` is applied as the value set its node answers, made before \
             the transaction applies, never as one operation"
                .into(),
        ),
        CompGraphAction::EditPinGroup { .. } => Err(
            "an `edit_pin_group` is applied as the disconnects, connects and value sets it is made \
             of, never as one operation"
                .into(),
        ),
        CompGraphAction::RemoveNote { note, .. } => Ok(CompGraphOperation::RemoveNote {
            note: staged_graph.note(the_note_named(&note)?)?,
        }),
        CompGraphAction::RemoveGroup { group, .. } => {
            let group = staged_graph.group(the_group_named(&group)?)?;
            Ok(CompGraphOperation::RemoveGroup {
                nodes: staged_graph.nodes_of_the_group(group.id),
                group,
            })
        }
        CompGraphAction::CollapseSelectionIntoSubgraph {
            nodes, name, label, ..
        } => {
            let nodes = nodes
                .iter()
                .map(|node| the_node_named(node, node_by_label))
                .collect::<Result<Vec<Uuid>, GraphRequestRefusal>>()?;
            let name = streamlib::sdk::graph::cast_exposed_name_to_url_safe(&name)
                .map_err(|casts_to_nothing| {
                    format!("the subgraph name `{name}` names nothing: {casts_to_nothing}")
                })?
                .into_owned();
            let fragment = Uuid::new_v4();
            let placed_comp = Uuid::new_v4();
            let kept = std::cell::RefCell::new(None);
            let collapsed = staged_graph
                .the_collapse_of_nodes_into_a_placed_comp(
                    &nodes,
                    fragment,
                    &name,
                    placed_comp,
                    &|end| {
                        pin_type_of_an_output_port(end)
                            .map_err(|refusal| refusal.words_kept_in(&kept))
                    },
                    &mut Uuid::new_v4,
                )
                .map_err(|why| GraphRequestRefusal::kept_in_or(&kept, why))?;
            let path = ProjectRelativeAssetPath::parse_for_an_asset_put_there(&format!(
                "{}/{name}{GRAPH_DOCUMENT_FILE_SUFFIX}",
                ProjectAssetKind::Comp.standard_folder_in_a_project()
            ))?;
            *placed_comp_a_collapse_saves = Some(PlacedCompACollapseSaves {
                placed_comp,
                document: CompGraphDocument::from_value(
                    collapsed.placed_comp_document.clone(),
                )?,
                creation: ProjectOperation::CompDocument(
                    ProjectCompDocumentOperation::CreateCompDocument {
                        comp: placed_comp,
                        path,
                        document: collapsed.placed_comp_document,
                    },
                ),
            });
            label_the_node(label, fragment, node_by_label)?;
            Ok(CompGraphOperation::FoldIntoFragment {
                fold: collapsed.fold,
            })
        }
        CompGraphAction::UnlockSubgraph { fragment, .. } => {
            let kept = std::cell::RefCell::new(None);
            Ok(CompGraphOperation::UnfoldFragment {
                fold: staged_graph
                    .the_fold_a_fragment_unfolds(
                        the_node_named(&fragment, node_by_label)?,
                        &|held_comp| {
                            document_of_a_placed_comp(held_comp)
                                .map_err(|refusal| refusal.words_kept_in(&kept))
                        },
                        &mut Uuid::new_v4,
                    )
                    .map_err(|why| GraphRequestRefusal::kept_in_or(&kept, why))?,
            })
        }
    }
}

/// Whether `link`, once `staged_graph` holds it, closes a loop every node of which is a
/// function node and none a `PreviousValue` node: the loop the compiler refuses.
pub(super) fn the_link_closes_a_loop_of_function_nodes_no_previous_value_node_is_in(
    staged_graph: &CompGraphDocument,
    link: &CompGraphDocumentLink,
    function_nodes_of_the_running_project: &FunctionNodesOfTheRunningProject<'_>,
) -> Result<bool, GraphRequestRefusal> {
    let links = staged_graph.links();
    let nodes_reached_from = |node: Uuid, may_pass_through: &dyn Fn(Uuid) -> bool| {
        let mut reached = HashSet::from([node]);
        let mut nodes_to_walk_from = vec![node];
        while let Some(walked_from) = nodes_to_walk_from.pop() {
            for held in &links {
                if held.source.node == walked_from
                    && may_pass_through(held.target.node)
                    && reached.insert(held.target.node)
                {
                    nodes_to_walk_from.push(held.target.node);
                }
            }
        }
        reached
    };
    if !nodes_reached_from(link.target.node, &|_| true).contains(&link.source.node) {
        return Ok(false);
    }
    let previous_value_nodes: HashSet<Uuid> = staged_graph
        .nodes()
        .into_iter()
        .filter(|node| node.node_type == PREVIOUS_VALUE_NODE_TYPE)
        .map(|node| node.id)
        .collect();
    let function_nodes = function_nodes_of_the_running_project()?;
    let may_be_in_the_loop =
        |node: Uuid| function_nodes.contains(&node) && !previous_value_nodes.contains(&node);
    Ok(may_be_in_the_loop(link.target.node)
        && nodes_reached_from(link.target.node, &may_be_in_the_loop).contains(&link.source.node))
}

/// The addition of a `PreviousValue` node to `staged_graph` with `link` carried through it,
/// drawn halfway between the two nodes `link` joins when the canvas places both.
pub(super) fn the_previous_value_node_added_on_the_link(
    staged_graph: &CompGraphDocument,
    link: CompGraphDocumentLink,
) -> WhatAConnectAsks {
    a_node_added_on_the_link(staged_graph, link, NodeCarryingTheLink::closing_a_loop())
}

/// The addition of `convert_node` to `staged_graph` with `link` carried through it: holding the
/// settings its conversion picked, drawn collapsed, halfway between the two nodes `link` joins
/// when the canvas places both.
fn the_convert_node_added_on_the_link(
    staged_graph: &CompGraphDocument,
    link: CompGraphDocumentLink,
    convert_node: &ConvertNodeToInsert,
) -> WhatAConnectAsks {
    a_node_added_on_the_link(
        staged_graph,
        link,
        NodeCarryingTheLink::converting_pin_types(convert_node),
    )
}

/// A node a connect adds on the link it asks for: its type, the input and output the link is
/// carried through, the input values it holds, whether the canvas draws it collapsed, and why it
/// is added.
struct NodeCarryingTheLink<'node> {
    node_type: &'node str,
    input_port: &'node str,
    output_port: &'node str,
    input_values: Map<String, Value>,
    collapsed: Option<bool>,
    because: GraphTransactionNodeInsertedBecause,
}

impl<'node> NodeCarryingTheLink<'node> {
    /// A `PreviousValue` node, added because the link closes a loop of function nodes.
    fn closing_a_loop() -> Self {
        Self {
            node_type: PREVIOUS_VALUE_NODE_TYPE,
            input_port: PREVIOUS_VALUE_NODE_INPUT_PORT,
            output_port: PREVIOUS_VALUE_NODE_OUTPUT_PORT,
            input_values: Map::new(),
            collapsed: None,
            because: GraphTransactionNodeInsertedBecause::ClosesALoop,
        }
    }

    /// `convert_node`, holding the settings its conversion picked and drawn collapsed, added
    /// because the link's two pin types connect only through it.
    fn converting_pin_types(convert_node: &'node ConvertNodeToInsert) -> Self {
        let conversion = &convert_node.conversion;
        Self {
            node_type: conversion.node_type.as_str(),
            input_port: &conversion.input_port_name,
            output_port: &conversion.output_port_name,
            input_values: convert_node.input_values.clone(),
            collapsed: Some(true),
            because: GraphTransactionNodeInsertedBecause::ConvertsPinTypes,
        }
    }
}

/// The addition of `carrying` to `staged_graph`, with no name of its own, `link` carried through
/// it, drawn halfway between the two nodes `link` joins when the canvas places both.
fn a_node_added_on_the_link(
    staged_graph: &CompGraphDocument,
    link: CompGraphDocumentLink,
    carrying: NodeCarryingTheLink<'_>,
) -> WhatAConnectAsks {
    let canvas_position_of = |node: Uuid| {
        let [x, y] = staged_graph.node(node).ok()?.studio.position?;
        Some((x.as_f64()?, y.as_f64()?))
    };
    let position_halfway_along_the_link = canvas_position_of(link.source.node)
        .zip(canvas_position_of(link.target.node))
        .and_then(|((source_x, source_y), (target_x, target_y))| {
            Some([
                serde_json::Number::from_f64((source_x + target_x) / 2.0)?,
                serde_json::Number::from_f64((source_y + target_y) / 2.0)?,
            ])
        });
    let added_node = Uuid::new_v4();
    let operation = CompGraphOperation::AddNode {
        node: CompGraphDocumentNode {
            id: added_node,
            name: String::new(),
            node_type: carrying.node_type.to_owned(),
            input_values: carrying.input_values,
            exposed_config_fields: Vec::new(),
            studio: Box::new(CompGraphNodeStudioFields {
                position: position_halfway_along_the_link,
                collapsed: carrying.collapsed,
                ..CompGraphNodeStudioFields::default()
            }),
            fragment: None,
        },
        links: vec![
            CompGraphDocumentLink {
                source: link.source.clone(),
                target: CompGraphDocumentLinkEnd {
                    node: added_node,
                    port: carrying.input_port.to_owned(),
                    member: None,
                },
            },
            CompGraphDocumentLink {
                source: CompGraphDocumentLinkEnd {
                    node: added_node,
                    port: carrying.output_port.to_owned(),
                    member: None,
                },
                target: link.target.clone(),
            },
        ],
    };
    WhatAConnectAsks::ThroughANode {
        operation: Box::new(operation),
        original_link: link,
        because: carrying.because,
    }
}

/// The node `node` of `document`, or the refusal coded `node_not_found` when the document holds
/// none of that UUID.
fn the_node_the_document_holds(
    document: &CompGraphDocument,
    node: Uuid,
) -> Result<CompGraphDocumentNode, GraphRequestRefusal> {
    document.node(node).map_err(|not_read| match not_read {
        NodeNotRead::NoSuchNode(why) => {
            GraphRequestRefusal::of_a_node_not_found(&node.to_string(), why)
        }
        NodeNotRead::DoesNotRead(why) => why.into(),
    })
}

fn the_note_named(note: &str) -> Result<Uuid, String> {
    Uuid::parse_str(note)
        .map_err(|_| format!("`{note}` is no note's UUID; `graph` lists each note's under `notes`"))
}

fn the_group_named(group: &str) -> Result<Uuid, String> {
    Uuid::parse_str(group).map_err(|_| {
        format!("`{group}` is no group's UUID; `graph` lists each group's under `groups`")
    })
}

/// The refresh of `held`, a fragment node, by `placed`, a fresh run of its generator: each node
/// the run builds keeps the UUID of the node of the same name `held` stores.
fn the_refresh_of_a_fragment_node_by_a_run(
    held: CompGraphDocumentNode,
    placed: CompGraphFragmentNodeAGeneratorRunPlaced,
) -> Result<CompGraphOperation, GraphRequestRefusal> {
    let CompGraphDocumentNode {
        id,
        node_type,
        input_values,
        fragment: Some(previous_fragment),
        ..
    } = held
    else {
        return Err(format!("node {} stores no fragment for a run to refresh", held.id).into());
    };
    let fragment = fragment_with_each_node_uuid_kept_by_its_name(
        &placed.fragment,
        Some(&previous_fragment),
        &mut Uuid::new_v4,
    )?;
    Ok(CompGraphOperation::RefreshFragment {
        node: id,
        from: CompGraphFragmentPlacement {
            generator: node_type,
            input_values,
            fragment: *previous_fragment,
        },
        to: CompGraphFragmentPlacement {
            generator: placed.generator,
            input_values: placed.input_values,
            fragment,
        },
    })
}

/// The refresh of `held`, a fragment node a graph generator placed, run again with the value
/// `value` set on its setting `input`, or with the setting taken off when `value` is `None`,
/// beside every other value it holds. A setting has no member.
fn the_refresh_of_a_generated_fragment_with_one_setting_set(
    held: CompGraphDocumentNode,
    input: String,
    member: Option<String>,
    value: Option<Value>,
    run_the_graph_generator: &GraphGeneratorRunOfTheComp<'_>,
) -> Result<CompGraphOperation, GraphRequestRefusal> {
    if let Some(member) = member {
        return Err(format!(
            "node {} `{}` is placed by graph generator `{}`, whose setting `{input}` is set \
             whole and has no member `{member}`",
            held.id, held.name, held.node_type
        )
        .into());
    }
    let mut input_values = held.input_values.clone();
    match value {
        Some(value) => input_values.insert(input, value),
        None => input_values.remove(&input),
    };
    let placed = the_fragment_node_a_run_places(
        run_the_graph_generator,
        &held.node_type,
        Some(&held.name),
        &input_values,
    )?;
    the_refresh_of_a_fragment_node_by_a_run(held, placed)
}

/// Whether `input` is one of the settings the run of the generator that placed `held` declared,
/// which a set runs that generator again with; any other input of `held` is set as it holds it.
fn a_setting_its_generator_promotes(held: &CompGraphDocumentNode, input: &str) -> bool {
    held.fragment
        .as_deref()
        .and_then(|fragment| fragment.get("settings"))
        .and_then(Value::as_array)
        .is_some_and(|settings| settings.iter().any(|setting| setting["name"] == input))
}

/// The fragment node one run of `generator`, named `name` and given `input_values`, places.
fn the_fragment_node_a_run_places(
    run_the_graph_generator: &GraphGeneratorRunOfTheComp<'_>,
    generator: &str,
    name: Option<&str>,
    input_values: &Map<String, Value>,
) -> Result<CompGraphFragmentNodeAGeneratorRunPlaced, GraphRequestRefusal> {
    Ok(
        serde_json::from_value(run_the_graph_generator(generator, name, input_values)?).map_err(
            |unread| {
                format!("graph generator `{generator}`'s run placed no fragment node: {unread}")
            },
        )?,
    )
}

/// The fragment node one graph generator run places, as the run entry prints it: its nodes
/// and links by name.
#[derive(Deserialize)]
struct CompGraphFragmentNodeAGeneratorRunPlaced {
    name: String,
    #[serde(rename = "type")]
    generator: String,
    #[serde(default)]
    input_values: Map<String, Value>,
    fragment: Value,
}

/// The input values a `GetVariable` takes when `value` is set on its `variable`, the variable
/// it reads chosen by name: the UUID of the setter of it on `staged_graph`'s level, so renaming
/// the variable later keeps the get reading it, in place of whichever setter it named. Any other
/// value, a cleared one included, is set as written and lets go of the setter it named. `None`
/// for any other set.
fn the_input_values_of_a_get_choosing_a_variable(
    held: &CompGraphDocumentNode,
    input: &str,
    member: Option<&str>,
    value: Option<&Value>,
    staged_graph: &CompGraphDocument,
) -> Option<Map<String, Value>> {
    if held.node_type != GET_VARIABLE_NODE_TYPE
        || input != GRAPH_VARIABLE_NAME_CONFIG_KEY
        || member.is_some()
    {
        return None;
    }
    if let Some(Value::String(variable)) = value
        && !variable.is_empty()
    {
        return Some(the_input_values_of_a_get_reading(variable, staged_graph));
    }
    let mut to = held.input_values.clone();
    to.remove(GET_VARIABLE_SET_VARIABLE_CONFIG_KEY);
    match value {
        Some(value) => to.insert(GRAPH_VARIABLE_NAME_CONFIG_KEY.to_owned(), value.clone()),
        None => to.remove(GRAPH_VARIABLE_NAME_CONFIG_KEY),
    };
    Some(to)
}
