// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Graph variables: `SetVariable` names a value and any number of
//! `GetVariable` nodes read it with no wire drawn.
//!
//! A variable holds nothing at run time. A port's output resolves each get's
//! links to links from the setter's source port, so the variable keeps that
//! port's type and its readers are checked as any link is. A node reference
//! resolves each config value naming a get to the node the setter names, a
//! reference edge checked against the type the reader's key takes.

use std::collections::{HashMap, HashSet};

use streamlib_node_schema::{NODE_REFERENCE_NODE_KEY, node_name_a_config_value_references};

use crate::core::descriptors::NodeClassImportPath;
use crate::core::graph::PortInfo;
use crate::core::graph::graph_fragment_flattening::GraphFragmentsAsDrawn;
use crate::core::graph::graph_snapshot::{GraphSnapshot, GraphSnapshotLink, GraphSnapshotNode};
use crate::core::graph::input_values::{
    TakesAWireRendered, the_settings_rendered_reading_the_values_held,
};
use crate::core::graph::{cast_exposed_name_to_url_safe, names_listed_for_a_refusal};
use crate::core::json_schema::{
    GraphNodeComponentsOnTheWire, GraphNodeOutput, GraphNodePortOnTheWire, GraphNodePortsOnTheWire,
    GraphResponse, LinkOutput, LinkPortRefOutput, redraw_a_node_over_the_values_its_inputs_hold,
    the_values_held_on_no_input_of,
};
use crate::core::nodes::{
    NodeTypesOneProjectResolves, refuse_a_link_into_a_setting_of_a_node_of_the_graph_itself,
    the_settings_of_a_get_variable_offering, the_settings_of_a_node_type_of_the_graph_itself,
    the_value_port_of_a_graph_variable_node,
};
use crate::core::{Error, Result};
use graph_levels::GraphLevelsOfFlattenedFragments;
use streamlib_runtime_client_contract::local_api_wire_contract::GraphVariableOnTheWire;

mod graph_levels;
mod inputs_naming_a_get_drawn_again;

pub use streamlib_project_repository::{
    GET_VARIABLE_NODE_TYPE, GET_VARIABLE_SET_VARIABLE_CONFIG_KEY, GRAPH_VARIABLE_NAME_CONFIG_KEY,
    SET_VARIABLE_NODE_TYPE,
};

/// The config key a `SetVariable` holding a node reference holds it under.
pub const SET_VARIABLE_NODE_REFERENCE_CONFIG_KEY: &str = "node_reference";

/// The port a `SetVariable` takes a port's output on and a `GetVariable`
/// hands it on.
pub const GRAPH_VARIABLE_VALUE_PORT_NAME: &str = "value";

/// What a graph's variables resolved to: the graph the runtime runs, with no
/// variable node, and what was drawn, so `graph` renders the variables back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GraphVariablesAsDrawn {
    /// Every `SetVariable` and `GetVariable` node, as the graph wrote it.
    pub variable_nodes: Vec<GraphSnapshotNode>,
    /// Where each of [`Self::variable_nodes`] sat among the graph's nodes.
    pub variable_node_positions: Vec<usize>,
    /// Every link with an end on a variable node, as the graph wrote it.
    pub links_touching_a_variable_node: Vec<GraphSnapshotLink>,
    /// Where each of [`Self::links_touching_a_variable_node`] sat among the
    /// graph's links.
    pub positions_of_links_touching_a_variable_node: Vec<usize>,
    /// Every link the runtime runs that a get resolved to.
    pub links_resolved_from_a_variable: Vec<LinkResolvedFromAGraphVariable>,
    /// Each config that named a get, as drawn and as resolved, by the cast of
    /// its node's name.
    pub configs_naming_a_get_by_node_name: HashMap<String, ConfigNamingAGet>,
    /// What each `GetVariable` reads, by the cast of its node's name.
    pub what_each_get_reads: HashMap<String, WhatAGetVariableReads>,
}

/// What one `GetVariable` reads: the value its setter holds, and every variable a setter on
/// its level or an enclosing one sets, which it may read instead.
#[derive(Debug, Clone, PartialEq)]
pub struct WhatAGetVariableReads {
    /// The variable it reads: the one its setter sets now, when it names its setter, or the
    /// one it names; `None` while the setter it names is gone.
    pub variable: Option<String>,
    /// Every variable it may read, sorted.
    pub variables_it_may_read: Vec<String>,
    /// What the setter of its variable holds; `None` while no setter sets it.
    pub value: Option<ValueASetVariableHolds>,
}

/// A node's config that named a get: as drawn, and as the runtime runs it.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigNamingAGet {
    /// The input values as the graph wrote them, naming the get.
    pub as_drawn: serde_json::Map<String, serde_json::Value>,
    /// The input values the runtime runs, naming the setter's node.
    pub as_resolved: serde_json::Map<String, serde_json::Value>,
}

impl GraphVariablesAsDrawn {
    /// Render the variables into `graph_response`, a render of the graph the
    /// runtime runs: each variable node and each drawn link whose other end is
    /// still in the graph in, each link a get resolved to out, its live state
    /// carried on the get's drawn link, and each config naming a get as drawn
    /// while the runtime still runs it as resolved.
    pub fn render_into(&self, graph_response: &mut GraphResponse) {
        if self.variable_nodes.is_empty() {
            return;
        }
        let cast = |name: &str| {
            cast_exposed_name_to_url_safe(name)
                .map(std::borrow::Cow::into_owned)
                .unwrap_or_else(|_| name.to_string())
        };
        let same_end = |left: &LinkPortRefOutput, right: &LinkPortRefOutput| {
            cast(&left.node) == cast(&right.node) && cast(&left.port) == cast(&right.port)
        };
        let is_the_runtime_link = |rendered: &LinkOutput, link: &GraphSnapshotLink| {
            same_end(&rendered.source, &link.source) && same_end(&rendered.target, &link.target)
        };
        let mut rendered_links_resolved_from_a_variable = Vec::new();
        graph_response.links.retain(|rendered| {
            let resolved_from_a_variable = self
                .links_resolved_from_a_variable
                .iter()
                .any(|resolved| is_the_runtime_link(rendered, &resolved.link));
            if resolved_from_a_variable {
                rendered_links_resolved_from_a_variable.push(rendered.clone());
            }
            !resolved_from_a_variable
        });
        let casts_of_the_running_nodes: HashSet<String> = graph_response
            .nodes
            .iter()
            .map(|node| cast(&node.name))
            .collect();
        let variable_by_node_cast: HashMap<String, &str> = self
            .variable_nodes
            .iter()
            .filter_map(|node| {
                let node_cast = cast(&node.name);
                let variable = match self.what_each_get_reads.get(&node_cast) {
                    Some(reads) => reads.variable.as_deref(),
                    None => node
                        .input_values
                        .get(GRAPH_VARIABLE_NAME_CONFIG_KEY)
                        .and_then(serde_json::Value::as_str),
                };
                variable.map(|variable| (node_cast, variable))
            })
            .collect();
        for (drawn, drawn_position) in self
            .links_touching_a_variable_node
            .iter()
            .zip(&self.positions_of_links_touching_a_variable_node)
        {
            let source_cast = cast(&drawn.source.node);
            let target_cast = cast(&drawn.target.node);
            let end_is_in_the_graph = |end_cast: &String| {
                variable_by_node_cast.contains_key(end_cast)
                    || casts_of_the_running_nodes.contains(end_cast)
            };
            if !end_is_in_the_graph(&source_cast) || !end_is_in_the_graph(&target_cast) {
                continue;
            }
            let runtime_link = self
                .links_resolved_from_a_variable
                .iter()
                .find(|resolved| {
                    cast(&resolved.get_variable_node) == source_cast
                        && same_end(&resolved.link.target, &drawn.target)
                })
                .and_then(|resolved| {
                    rendered_links_resolved_from_a_variable
                        .iter()
                        .find(|rendered| is_the_runtime_link(rendered, &resolved.link))
                });
            if variable_by_node_cast.contains_key(&source_cast) && runtime_link.is_none() {
                continue;
            }
            let variable = variable_by_node_cast
                .get(&source_cast)
                .or_else(|| variable_by_node_cast.get(&target_cast))
                .copied()
                .unwrap_or_default();
            let mut drawn_link = runtime_link.cloned().unwrap_or_default();
            drawn_link.source = LinkPortRefOutput {
                node: source_cast,
                port: drawn.source.port.clone(),
                member: drawn.source.member.clone(),
            };
            drawn_link.target = LinkPortRefOutput {
                node: target_cast,
                port: drawn.target.port.clone(),
                member: drawn.target.member.clone(),
            };
            drawn_link.components.graph_variable = Some(GraphVariableOnTheWire {
                variable: Some(variable.to_string()),
            });
            let position = (*drawn_position).min(graph_response.links.len());
            graph_response.links.insert(position, drawn_link);
        }
        for node in &mut graph_response.nodes {
            let Some(config_naming_a_get) = self
                .configs_naming_a_get_by_node_name
                .get(&cast(&node.name))
            else {
                continue;
            };
            let running_settings = the_values_held_on_no_input_of(node);
            let resolved_settings: serde_json::Map<String, serde_json::Value> = config_naming_a_get
                .as_resolved
                .iter()
                .filter(|(name, _)| !node.ports.inputs.iter().any(|input| &input.name == *name))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            if resolved_settings == running_settings {
                redraw_a_node_over_the_values_its_inputs_hold(node, &config_naming_a_get.as_drawn);
            }
            inputs_naming_a_get_drawn_again::redraw_each_input_naming_a_get_the_node_still_holds_resolved(
                node,
                config_naming_a_get,
            );
        }
        for (variable_node, drawn_position) in self
            .variable_nodes
            .iter()
            .zip(&self.variable_node_positions)
        {
            let variable_node_cast = cast(&variable_node.name);
            let components = GraphNodeComponentsOnTheWire {
                graph_variable: Some(GraphVariableOnTheWire {
                    variable: variable_by_node_cast
                        .get(&variable_node_cast)
                        .map(|variable| variable.to_string()),
                }),
                ..GraphNodeComponentsOnTheWire::default()
            };
            let what_the_get_reads = self.what_each_get_reads.get(&variable_node_cast);
            let value_port = the_value_port_rendered(
                &variable_node.node_type,
                what_the_get_reads,
                &graph_response.nodes,
            );
            let is_a_setter = variable_node.node_type.as_str() == SET_VARIABLE_NODE_TYPE;
            let settings_declared = match what_the_get_reads {
                Some(reads) => {
                    the_settings_of_a_get_variable_offering(&reads.variables_it_may_read)
                }
                None => the_settings_of_a_node_type_of_the_graph_itself(&variable_node.node_type)
                    .unwrap_or(&[])
                    .to_vec(),
            };
            let mut values_its_settings_read = variable_node.input_values.clone();
            if let Some(variable) = what_the_get_reads.and_then(|reads| reads.variable.as_ref()) {
                values_its_settings_read.insert(
                    GRAPH_VARIABLE_NAME_CONFIG_KEY.to_string(),
                    serde_json::Value::String(variable.clone()),
                );
            }
            let settings = the_settings_rendered_reading_the_values_held(
                &settings_declared,
                &values_its_settings_read,
                TakesAWireRendered::ByTheRuleOnANodeOf(&variable_node.node_type),
            )
            .into_iter();
            let position = (*drawn_position).min(graph_response.nodes.len());
            graph_response.nodes.insert(
                position,
                GraphNodeOutput {
                    id: variable_node
                        .id
                        .map(|node_uuid| node_uuid.to_string())
                        .unwrap_or_default(),
                    node_type: variable_node.node_type.clone(),
                    kind: None,
                    language: None,
                    name: variable_node_cast,
                    ports: GraphNodePortsOnTheWire {
                        inputs: if is_a_setter {
                            settings.chain([value_port.clone()]).collect()
                        } else {
                            settings.collect()
                        },
                        outputs: if is_a_setter {
                            Vec::new()
                        } else {
                            vec![value_port]
                        },
                    },
                    input_values: variable_node.input_values.clone(),
                    studio: variable_node.studio.clone(),
                    inputs_waiting_for_a_value: Vec::new(),
                    components,
                    fragment: None,
                },
            );
        }
    }
}

/// The `value` port of a variable node of `node_type` as `graph` renders it among
/// `rendered_nodes`: a getter's as the output its setter is linked from renders, of that port's
/// type, when its setter holds one; else as the node type declares it, of any type.
fn the_value_port_rendered(
    node_type: &NodeClassImportPath,
    what_the_get_reads: Option<&WhatAGetVariableReads>,
    rendered_nodes: &[GraphNodeOutput],
) -> GraphNodePortOnTheWire {
    let declared = GraphNodePortOnTheWire::from(&PortInfo::from(
        &the_value_port_of_a_graph_variable_node(node_type)
            .expect("a variable node type declares its `value` port"),
    ));
    let Some(WhatAGetVariableReads {
        value: Some(ValueASetVariableHolds::PortOutput(setter_source)),
        ..
    }) = what_the_get_reads
    else {
        return declared;
    };
    let cast = |name: &str| {
        cast_exposed_name_to_url_safe(name)
            .map(std::borrow::Cow::into_owned)
            .unwrap_or_else(|_| name.to_string())
    };
    rendered_nodes
        .iter()
        .find(|node| cast(&node.name) == cast(&setter_source.node))
        .and_then(|node| {
            node.ports
                .outputs
                .iter()
                .find(|output| cast(&output.name) == cast(&setter_source.port))
        })
        .map(|source_port| GraphNodePortOnTheWire {
            name: declared.name.clone(),
            description: declared.description.clone(),
            ..source_port.clone()
        })
        .unwrap_or(declared)
}

/// One link the runtime runs in place of a get's drawn link.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkResolvedFromAGraphVariable {
    /// The link the runtime runs, from the setter's source port.
    pub link: GraphSnapshotLink,
    /// The variable the link resolved through.
    pub variable: String,
    /// The `GetVariable` node the drawn link left from.
    pub get_variable_node: String,
}

/// A graph with its variables resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphSnapshotWithVariablesResolved {
    /// The graph the runtime runs: no variable node, each get's links and
    /// references resolved.
    pub graph_the_runtime_runs: GraphSnapshot,
    /// What was drawn, for rendering.
    pub variables_as_drawn: GraphVariablesAsDrawn,
    /// Every `SetVariable` and its value, by the setter's name.
    pub values_the_set_variables_hold: Vec<SetVariableAndTheValueItHolds>,
}

/// Whether `node_type` is `SetVariable` or `GetVariable`.
pub fn is_a_graph_variable_node_type(node_type: &NodeClassImportPath) -> bool {
    matches!(
        node_type.as_str(),
        SET_VARIABLE_NODE_TYPE | GET_VARIABLE_NODE_TYPE
    )
}

/// What one `SetVariable` holds.
#[derive(Debug, Clone, PartialEq)]
pub enum ValueASetVariableHolds {
    /// The output port linked into its `value` input.
    PortOutput(LinkPortRefOutput),
    /// The node its `node_reference` config names.
    NodeReference(String),
    /// Nothing yet: no port is linked into its `value`, and it names no node.
    Nothing,
}

/// One `SetVariable` node and the value it holds, checked against the graph
/// whether or not a get reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct SetVariableAndTheValueItHolds {
    /// The `SetVariable` node's name, as the graph wrote it.
    pub set_variable_node: String,
    /// What it holds.
    pub value: ValueASetVariableHolds,
}

struct OneSetter<'graph> {
    node: &'graph GraphSnapshotNode,
    variable: String,
    holds: ValueASetVariableHolds,
}

/// The setter a `GetVariable` reads: the `SetVariable` node of a UUID, whatever variable it
/// sets, or, in a document written before a get named its setter, the setter of a variable.
#[derive(Debug, Clone)]
enum SetterAGetNames {
    OfUuid(uuid::Uuid),
    OfVariable(String),
}

impl GraphSnapshot {
    /// Resolve this graph's variables, refusing by name a get read with no
    /// setter or whose variable holds nothing yet, two setters of one name on
    /// one level, a setter holding both a port's output and a node reference,
    /// and a get read as the kind of value its variable does not hold. A setter
    /// holding neither, and a get nothing reads, are drawn as placed, so either
    /// is placed before what it holds or reads. A variable is set on the level
    /// of its setter, the comp or one of `fragments_flattened`, and a get
    /// reads the setter on its own level or else the nearest enclosing one. A
    /// graph with no variable node resolves to itself.
    pub fn with_graph_variables_resolved(
        &self,
        fragments_flattened: &GraphFragmentsAsDrawn,
        node_types: &NodeTypesOneProjectResolves,
    ) -> Result<GraphSnapshotWithVariablesResolved> {
        let variable_nodes: Vec<&GraphSnapshotNode> = self
            .nodes
            .iter()
            .filter(|node| is_a_graph_variable_node_type(&node.node_type))
            .collect();
        if variable_nodes.is_empty() {
            return Ok(GraphSnapshotWithVariablesResolved {
                graph_the_runtime_runs: self.clone(),
                variables_as_drawn: GraphVariablesAsDrawn::default(),
                values_the_set_variables_hold: Vec::new(),
            });
        }

        let mut node_by_cast: HashMap<String, &GraphSnapshotNode> = HashMap::new();
        for node in &self.nodes {
            let cast = cast_of(&node.name)?;
            if node_by_cast.insert(cast.clone(), node).is_some() {
                return Err(Error::NodeNameTaken {
                    name: node.name.clone(),
                    cast,
                });
            }
        }
        let type_of_the_node_by_cast =
            |cast: &str| node_by_cast.get(cast).map(|node| node.node_type.as_str());
        let is_a_get = |cast: &str| type_of_the_node_by_cast(cast) == Some(GET_VARIABLE_NODE_TYPE);
        let is_a_set = |cast: &str| type_of_the_node_by_cast(cast) == Some(SET_VARIABLE_NODE_TYPE);
        let variable_node_casts: HashSet<String> = variable_nodes
            .iter()
            .map(|node| cast_of(&node.name))
            .collect::<Result<_>>()?;
        let levels = GraphLevelsOfFlattenedFragments::of(fragments_flattened);
        let mut setter_of_each_get_by_cast: HashMap<String, SetterAGetNames> = HashMap::new();
        let mut setters_by_level_and_variable: HashMap<(String, String), OneSetter<'_>> =
            HashMap::new();
        for node in &variable_nodes {
            if node.node_type.as_str() == GET_VARIABLE_NODE_TYPE {
                refuse_a_key_a_variable_node_does_not_take(
                    node,
                    &[
                        GRAPH_VARIABLE_NAME_CONFIG_KEY,
                        GET_VARIABLE_SET_VARIABLE_CONFIG_KEY,
                    ],
                )?;
                setter_of_each_get_by_cast
                    .insert(cast_of(&node.name)?, the_setter_a_get_names(node)?);
                continue;
            }
            let variable = variable_a_node_names(node)?;
            let setter = OneSetter {
                node,
                holds: value_one_setter_holds(self, node, &variable, &is_a_get, &is_a_set)?,
                variable: variable.clone(),
            };
            if let Some(first) = setters_by_level_and_variable.insert(
                (levels.level_of(&node.name).to_string(), variable.clone()),
                setter,
            ) {
                return Err(Error::GraphError(format!(
                    "the variable `{variable}` is set by both `{}` and `{}`, and a variable \
                     has one setter on its level. Rename one of the variables, or remove one \
                     setter",
                    first.node.name, node.name
                )));
            }
        }

        let variables_a_get_may_read = |get_node: &str| -> Vec<String> {
            let mut level = levels.level_of(get_node);
            let mut variables = HashSet::new();
            loop {
                variables.extend(
                    setters_by_level_and_variable
                        .keys()
                        .filter(|(setter_level, _)| setter_level == level)
                        .map(|(_, set_variable)| set_variable.clone()),
                );
                if level.is_empty() {
                    break;
                }
                level = levels.level_of(level);
            }
            sorted(variables.iter())
        };
        let setter_of = |get_node: &str, names: &SetterAGetNames| -> Result<&OneSetter<'_>> {
            let mut level = levels.level_of(get_node);
            loop {
                let found = match names {
                    SetterAGetNames::OfVariable(variable) => {
                        setters_by_level_and_variable.get(&(level.to_string(), variable.clone()))
                    }
                    SetterAGetNames::OfUuid(setter_uuid) => setters_by_level_and_variable
                        .iter()
                        .find(|((setter_level, _), setter)| {
                            setter_level == level && setter.node.id == Some(*setter_uuid)
                        })
                        .map(|(_, setter)| setter),
                };
                if let Some(setter) = found {
                    return Ok(setter);
                }
                if level.is_empty() {
                    break;
                }
                level = levels.level_of(level);
            }
            let can_read =
                names_listed_for_a_refusal(variables_a_get_may_read(get_node), "no variable");
            Err(Error::GraphError(match names {
                SetterAGetNames::OfVariable(variable) => format!(
                    "`GetVariable` node `{get_node}` reads the variable `{variable}`, which no \
                     `SetVariable` on its level or an enclosing one sets. It can read: {can_read}"
                ),
                SetterAGetNames::OfUuid(setter_uuid) => format!(
                    "`GetVariable` node `{get_node}` reads the `SetVariable` node `{setter_uuid}`, \
                     which is gone from its level and every enclosing one. It can read: \
                     {can_read}"
                ),
            }))
        };

        let mut what_each_get_reads = HashMap::new();
        for get_node in variable_nodes
            .iter()
            .filter(|node| node.node_type.as_str() == GET_VARIABLE_NODE_TYPE)
        {
            let get_cast = cast_of(&get_node.name)?;
            let Some(names) = setter_of_each_get_by_cast.get(&get_cast) else {
                continue;
            };
            let setter = setter_of(&get_node.name, names).ok();
            what_each_get_reads.insert(
                get_cast,
                WhatAGetVariableReads {
                    variable: match (setter, names) {
                        (Some(setter), _) => Some(setter.variable.clone()),
                        (None, SetterAGetNames::OfVariable(variable)) => Some(variable.clone()),
                        (None, SetterAGetNames::OfUuid(_)) => None,
                    },
                    variables_it_may_read: variables_a_get_may_read(&get_node.name),
                    value: setter.map(|setter| setter.holds.clone()),
                },
            );
        }

        let mut runtime_links = Vec::new();
        let mut links_touching_a_variable_node = Vec::new();
        let mut positions_of_links_touching_a_variable_node = Vec::new();
        let mut links_resolved_from_a_variable = Vec::new();
        for (link_position, link) in self.links.iter().enumerate() {
            let source_cast = cast_of(&link.source.node)?;
            let target_cast = cast_of(&link.target.node)?;
            if !variable_node_casts.contains(&source_cast)
                && !variable_node_casts.contains(&target_cast)
            {
                runtime_links.push(link.clone());
                continue;
            }
            links_touching_a_variable_node.push(link.clone());
            positions_of_links_touching_a_variable_node.push(link_position);
            if is_a_set(&source_cast) {
                return Err(Error::GraphError(format!(
                    "a link leaves `SetVariable` node `{}`, which has no output: read a \
                     variable through a `GetVariable` node",
                    link.source.node
                )));
            }
            if let Some(get_node) = node_by_cast
                .get(&target_cast)
                .filter(|_| is_a_get(&target_cast))
            {
                refuse_a_link_into_a_setting_of_a_node_of_the_graph_itself(
                    &get_node.node_type,
                    &get_node.name,
                    &link.target.port,
                )?;
                return Err(Error::GraphError(format!(
                    "a link enters `GetVariable` node `{}`, which has no input: set a \
                     variable by linking into a `SetVariable` node",
                    link.target.node
                )));
            }
            if is_a_set(&target_cast) {
                continue;
            }
            let Some(names) = setter_of_each_get_by_cast.get(&source_cast) else {
                continue;
            };
            refuse_a_variable_port_other_than_value(&link.source, "a link leaves")?;
            let setter = setter_of(&link.source.node, names)?;
            let variable = &setter.variable;
            let setter_source = match &setter.holds {
                ValueASetVariableHolds::PortOutput(setter_source) => setter_source,
                ValueASetVariableHolds::NodeReference(_) => {
                    return Err(Error::GraphError(format!(
                        "`GetVariable` node `{}` is linked to `{}/{}`, and its variable \
                         `{variable}` holds a node reference, which a config key reads, never \
                         a link",
                        link.source.node, link.target.node, link.target.port
                    )));
                }
                ValueASetVariableHolds::Nothing => {
                    return Err(the_refusal_of_a_get_of_a_variable_holding_nothing(
                        &link.source.node,
                        &format!("is linked to `{}/{}`", link.target.node, link.target.port),
                        variable,
                        setter,
                    ));
                }
            };
            let resolved = GraphSnapshotLink {
                source: setter_source.clone(),
                target: link.target.clone(),
            };
            runtime_links.push(resolved.clone());
            links_resolved_from_a_variable.push(LinkResolvedFromAGraphVariable {
                link: resolved,
                variable: variable.clone(),
                get_variable_node: link.source.node.clone(),
            });
        }

        let mut configs_naming_a_get_by_node_name = HashMap::new();
        let mut runtime_nodes = Vec::new();
        for node in &self.nodes {
            if is_a_graph_variable_node_type(&node.node_type) {
                continue;
            }
            let mut resolved_input_values = node.input_values.clone();
            let mut named_a_get = false;
            let mut resolve_a_get = |config_key_path: &str, referenced: &str| {
                let Ok(referenced_cast) = cast_of(referenced) else {
                    return Ok(None);
                };
                if is_a_set(&referenced_cast) {
                    return Err(Error::GraphError(format!(
                        "node `{}`'s `{config_key_path}` names `SetVariable` node \
                             `{referenced}`: read a variable through a `GetVariable` node",
                        node.name
                    )));
                }
                let Some(names) = setter_of_each_get_by_cast.get(&referenced_cast) else {
                    return Ok(None);
                };
                let setter = setter_of(referenced, names)?;
                let variable = &setter.variable;
                let referenced_node = match &setter.holds {
                    ValueASetVariableHolds::NodeReference(referenced_node) => referenced_node,
                    ValueASetVariableHolds::PortOutput(_) => {
                        return Err(Error::GraphError(format!(
                            "node `{}`'s `{config_key_path}` reads `GetVariable` node \
                             `{referenced}`, and its variable `{variable}` holds a port's \
                             output, which a link reads, never a config value",
                            node.name
                        )));
                    }
                    ValueASetVariableHolds::Nothing => {
                        return Err(the_refusal_of_a_get_of_a_variable_holding_nothing(
                            referenced,
                            &format!("is read by node `{}`'s `{config_key_path}`", node.name),
                            variable,
                            setter,
                        ));
                    }
                };
                named_a_get = true;
                Ok(Some(referenced_node.clone()))
            };
            let inputs_and_settings = crate::core::json_schema::InputsAndSettingsOfANodeType::of(
                node_types,
                &node.node_type,
            );
            let inputs_holding_a_node_reference: std::collections::HashSet<String> =
                crate::core::graph::config_keys_of_a_node_type_holding_a_node_reference(
                    node_types,
                    &node.node_type,
                )
                .into_iter()
                .map(|key| key.config_key)
                .collect();
            for (input, value) in resolved_input_values.iter_mut().filter(|(input, _)| {
                inputs_and_settings.is_a_settings_value(input)
                    || inputs_holding_a_node_reference.contains(*input)
            }) {
                resolve_each_config_value_naming_a_get(
                    value,
                    &format!("config[{input:?}]"),
                    &mut resolve_a_get,
                )?;
            }
            if named_a_get {
                configs_naming_a_get_by_node_name.insert(
                    cast_of(&node.name)?,
                    ConfigNamingAGet {
                        as_drawn: node.input_values.clone(),
                        as_resolved: resolved_input_values.clone(),
                    },
                );
            }
            runtime_nodes.push(GraphSnapshotNode {
                input_values: resolved_input_values,
                ..node.clone()
            });
        }

        let mut values_the_set_variables_hold: Vec<SetVariableAndTheValueItHolds> =
            setters_by_level_and_variable
                .values()
                .map(|setter| SetVariableAndTheValueItHolds {
                    set_variable_node: setter.node.name.clone(),
                    value: setter.holds.clone(),
                })
                .collect();
        values_the_set_variables_hold
            .sort_by(|left, right| left.set_variable_node.cmp(&right.set_variable_node));

        Ok(GraphSnapshotWithVariablesResolved {
            values_the_set_variables_hold,
            graph_the_runtime_runs: GraphSnapshot {
                asset: self.asset,
                display_name: self.display_name.clone(),
                project_id: self.project_id.clone(),
                clock: self.clock.clone(),
                graphics_frames_in_flight: self.graphics_frames_in_flight,
                project_root: self.project_root,
                comps_that_do_not_read: self.comps_that_do_not_read.clone(),
                nodes: runtime_nodes,
                links: runtime_links,
                groups: self.groups.clone(),
                studio: self.studio.clone(),
            },
            variables_as_drawn: GraphVariablesAsDrawn {
                variable_node_positions: self
                    .nodes
                    .iter()
                    .enumerate()
                    .filter(|(_, node)| is_a_graph_variable_node_type(&node.node_type))
                    .map(|(position, _)| position)
                    .collect(),
                variable_nodes: variable_nodes.into_iter().cloned().collect(),
                links_touching_a_variable_node,
                positions_of_links_touching_a_variable_node,
                links_resolved_from_a_variable,
                configs_naming_a_get_by_node_name,
                what_each_get_reads,
            },
        })
    }
}

/// What `setter` holds: the one link into its `value` port, or its
/// `node_reference` config, and never both or neither.
fn value_one_setter_holds(
    graph: &GraphSnapshot,
    setter: &GraphSnapshotNode,
    variable: &str,
    is_a_get: &dyn Fn(&str) -> bool,
    is_a_set: &dyn Fn(&str) -> bool,
) -> Result<ValueASetVariableHolds> {
    refuse_a_key_a_variable_node_does_not_take(
        setter,
        &[
            GRAPH_VARIABLE_NAME_CONFIG_KEY,
            SET_VARIABLE_NODE_REFERENCE_CONFIG_KEY,
        ],
    )?;
    let setter_cast = cast_of(&setter.name)?;
    let mut links_in = Vec::new();
    for link in &graph.links {
        if cast_of(&link.target.node)? == setter_cast {
            refuse_a_link_into_a_setting_of_a_node_of_the_graph_itself(
                &setter.node_type,
                &setter.name,
                &link.target.port,
            )?;
            refuse_a_variable_port_other_than_value(&link.target, "a link enters")?;
            links_in.push(link);
        }
    }
    let node_reference = setter
        .input_values
        .get(SET_VARIABLE_NODE_REFERENCE_CONFIG_KEY)
        .filter(|value| !value.is_null());
    match (links_in.as_slice(), node_reference) {
        ([link], None) => {
            if is_a_get(&cast_of(&link.source.node)?) {
                return Err(Error::GraphError(format!(
                    "`SetVariable` node `{}` takes its value from `GetVariable` node `{}`; \
                     link it from the port that variable's setter takes",
                    setter.name, link.source.node
                )));
            }
            Ok(ValueASetVariableHolds::PortOutput(link.source.clone()))
        }
        ([], Some(reference)) => {
            let referenced = node_name_a_config_value_references(reference).ok_or_else(|| {
                Error::GraphError(format!(
                    "`SetVariable` node `{}`'s `{SET_VARIABLE_NODE_REFERENCE_CONFIG_KEY}` \
                     holds {reference}, and it holds a reference to a node, written \
                     {{\"node\": \"<name>\"}}. Pass the reference `add` returned",
                    setter.name
                ))
            })?;
            let referenced_cast = cast_of(referenced)?;
            if is_a_get(&referenced_cast) || is_a_set(&referenced_cast) {
                return Err(Error::GraphError(format!(
                    "`SetVariable` node `{}` holds variable node `{referenced}`; a variable \
                     holds a node that runs, never another variable",
                    setter.name
                )));
            }
            Ok(ValueASetVariableHolds::NodeReference(
                referenced.to_string(),
            ))
        }
        ([], None) => Ok(ValueASetVariableHolds::Nothing),
        (_, Some(_)) => Err(Error::GraphError(format!(
            "`SetVariable` node `{}` sets the variable `{variable}` both from a link and \
             from its `{SET_VARIABLE_NODE_REFERENCE_CONFIG_KEY}` config; a variable holds \
             one value",
            setter.name
        ))),
        (_, None) => Err(Error::GraphError(format!(
            "`SetVariable` node `{}` sets the variable `{variable}` from {} links; a \
             variable holds one port's output",
            setter.name,
            links_in.len()
        ))),
    }
}

/// Why `GetVariable` node `get_node`, which `is_read` says how something reads, cannot be read:
/// its variable `variable`, set by `setter`, holds nothing yet.
fn the_refusal_of_a_get_of_a_variable_holding_nothing(
    get_node: &str,
    is_read: &str,
    variable: &str,
    setter: &OneSetter<'_>,
) -> Error {
    Error::GraphError(format!(
        "`GetVariable` node `{get_node}` {is_read}, and its variable `{variable}` holds nothing \
         yet: link a port into the `{GRAPH_VARIABLE_VALUE_PORT_NAME}` input of `SetVariable` \
         node `{}`, or name a node in its `{SET_VARIABLE_NODE_REFERENCE_CONFIG_KEY}` input",
        setter.node.name
    ))
}

/// Replace each node reference in `config_value` that `resolve` resolves with
/// the node it names, at any depth, naming each by its key path.
fn resolve_each_config_value_naming_a_get(
    config_value: &mut serde_json::Value,
    key_path: &str,
    resolve: &mut dyn FnMut(&str, &str) -> Result<Option<String>>,
) -> Result<()> {
    if let Some(referenced) = node_name_a_config_value_references(config_value) {
        if let Some(resolved) = resolve(key_path, referenced)? {
            *config_value = serde_json::json!({ NODE_REFERENCE_NODE_KEY: resolved });
        }
        return Ok(());
    }
    match config_value {
        serde_json::Value::Object(object) => {
            for (key, value) in object.iter_mut() {
                resolve_each_config_value_naming_a_get(
                    value,
                    &format!("{key_path}[{key:?}]"),
                    resolve,
                )?;
            }
        }
        serde_json::Value::Array(items) => {
            for (index, item) in items.iter_mut().enumerate() {
                resolve_each_config_value_naming_a_get(
                    item,
                    &format!("{key_path}[{index}]"),
                    resolve,
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The setter `get_node` names: the `SetVariable` node of the UUID its `set_variable` holds,
/// or else the setter of the variable its `variable` names.
fn the_setter_a_get_names(get_node: &GraphSnapshotNode) -> Result<SetterAGetNames> {
    let Some(named) = get_node
        .input_values
        .get(GET_VARIABLE_SET_VARIABLE_CONFIG_KEY)
        .filter(|value| !value.is_null())
    else {
        return variable_a_node_names(get_node).map(SetterAGetNames::OfVariable);
    };
    named
        .as_str()
        .and_then(|named| uuid::Uuid::parse_str(named).ok())
        .map(SetterAGetNames::OfUuid)
        .ok_or_else(|| {
            Error::GraphError(format!(
                "`GetVariable` node `{}`'s `{GET_VARIABLE_SET_VARIABLE_CONFIG_KEY}` holds \
                 {named}, and it holds the UUID of the `SetVariable` node it reads",
                get_node.name
            ))
        })
}

fn variable_a_node_names(node: &GraphSnapshotNode) -> Result<String> {
    node.input_values
        .get(GRAPH_VARIABLE_NAME_CONFIG_KEY)
        .and_then(serde_json::Value::as_str)
        .filter(|variable| !variable.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            Error::GraphError(format!(
                "variable node `{}` names no variable: its config takes \
                 `{GRAPH_VARIABLE_NAME_CONFIG_KEY}`, a non-empty string",
                node.name
            ))
        })
}

fn refuse_a_key_a_variable_node_does_not_take(
    node: &GraphSnapshotNode,
    keys_it_takes: &[&str],
) -> Result<()> {
    let Some(unread_key) = node
        .input_values
        .keys()
        .find(|key| !keys_it_takes.contains(&key.as_str()))
    else {
        return Ok(());
    };
    Err(Error::GraphError(format!(
        "variable node `{}` carries the config key `{unread_key}`, which it does not take. \
         It takes: {}",
        node.name,
        keys_it_takes
            .iter()
            .map(|key| format!("`{key}`"))
            .collect::<Vec<_>>()
            .join(", ")
    )))
}

fn refuse_a_variable_port_other_than_value(
    end: &LinkPortRefOutput,
    how_the_link_meets_it: &str,
) -> Result<()> {
    if cast_exposed_name_to_url_safe(&end.port)
        .is_ok_and(|port_cast| port_cast == GRAPH_VARIABLE_VALUE_PORT_NAME)
    {
        return Ok(());
    }
    Err(Error::GraphError(format!(
        "{how_the_link_meets_it} variable node `{}` at the port `{}`; a variable node's one \
         port is `{GRAPH_VARIABLE_VALUE_PORT_NAME}`",
        end.node, end.port
    )))
}

fn cast_of(name: &str) -> Result<String> {
    Ok(cast_exposed_name_to_url_safe(name)?.into_owned())
}

fn sorted<'a>(names: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut names: Vec<String> = names.cloned().collect();
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod gets_naming_their_setter_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod variables_rendered_tests;
