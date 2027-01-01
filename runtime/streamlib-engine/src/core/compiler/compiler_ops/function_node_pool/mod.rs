// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The project's function node pool: one helper per project that evaluates each
//! island no reader can evaluate itself and publishes its output on a channel, once on each tick
//! of the project's beat at that tick's own time. An island that hands a picture, audio or
//! another heavy message on as it read it is carried by a second pool, which keeps up with a
//! source off the beat by looking more often than the beat falls.
//!
//! A link from such an island into its reader is carried as two: the island
//! into an input of the pool, and a channel from the matching output of the
//! pool into the reader's port.

use serde_json::Value as JsonValue;

mod carries_handed_to_the_running_pool;
pub(crate) use carries_handed_to_the_running_pool::{
    CarriesHandedToTheRunningFunctionNodePool, hand_each_running_function_node_pool_its_carries,
};

use super::function_node_island::runs_inside_the_read_of_each_node_it_feeds;
use crate::core::NodeRunId;
use crate::core::descriptors::{
    DeclaredPinType, NodeClassImportPath, NodeClassShortName, NodeDescriptor, NodeKind,
    PinAnnotations, PinDeclaration, PinType, PortDescriptor, ResolvedPin,
};
use crate::core::error::{Error, Result};
use crate::core::execution::ProcessExecution;
use crate::core::graph::{
    Graph, GraphEdgeWithComponents, GraphNodeWithComponents, InputLinkPortRef, Link,
    LinkCarriedThroughTheFunctionNodePoolComponent, LinkUniqueId, OutOfProcessLinkWiringComponent,
    OutputLinkPortRef, PortInfo, the_input_an_output_takes_the_type_of,
    the_pin_a_link_out_of_an_output_carries,
};
use crate::core::nodes::NodeSpec;
use crate::core::pin_value_packing::message_kind_of;
use streamlib_ipc_types::DataChannelPayloadDescriptorKind;

pub(crate) const FUNCTION_NODE_POOL_NODE_TYPE: &str =
    "tatolab.runtime._function_node_pool:FunctionNodePool";

/// The input value of the pool naming every link it carries.
pub(crate) const FUNCTION_NODE_POOL_CARRIES_INPUT: &str = "carries";

/// The key of a carry naming how the pool writes what the island answers.
const CARRY_WRITTEN_AS_KEY: &str = "written_as";

/// A carry whose island answers a record, which the pool writes as a Records message.
const CARRY_WRITTEN_AS_A_RECORD: &str = "record";

/// A carry whose island answers a message the pool hands on as it was read: a control message,
/// or one the island hands on unread.
const CARRY_HANDED_ON_AS_A_MESSAGE: &str = "message";

/// Every carry `pool` names under [`FUNCTION_NODE_POOL_CARRIES_INPUT`]; none when it names none.
pub(crate) fn every_carry_of(pool: &crate::core::graph::GraphNode) -> Vec<JsonValue> {
    pool.input_values
        .get(FUNCTION_NODE_POOL_CARRIES_INPUT)
        .and_then(JsonValue::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Whether `pool` writes the carry out of its output `output_port` as it sets up, a carry into
/// an input its reader is first built with.
pub(crate) fn writes_the_carry_out_of_as_it_sets_up(
    pool: &crate::core::graph::GraphNode,
    output_port: &str,
) -> bool {
    every_carry_of(pool).iter().any(|carry| {
        carry.get(CARRY_OUTPUT_PORT_KEY).and_then(JsonValue::as_str) == Some(output_port)
            && carry.get(CARRY_WRITTEN_AT_SETUP_KEY) == Some(&JsonValue::Bool(true))
    })
}

/// The key of a carry naming the pool output it writes.
const CARRY_OUTPUT_PORT_KEY: &str = "output_port";

/// The key of a carry its pool writes as it sets up, a carry into an input its reader is first
/// built with.
const CARRY_WRITTEN_AT_SETUP_KEY: &str = "written_at_setup";

/// The input value of the pool that hands messages on, saying it does.
const HANDS_MESSAGES_ON_INPUT: &str = "hands_messages_on";

/// How often the pool that hands messages on looks for one.
const INTERVAL_MS_OF_THE_POOL_HANDING_MESSAGES_ON: u32 = 10;

/// Which of a project's two function node pools carries an island.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FunctionNodePoolKind {
    /// Values its function nodes compute, once on each tick of the beat.
    ValuesOnEachTick,
    /// Pictures, audio and other heavy messages handed on as they were read.
    MessagesHandedOn,
}

impl FunctionNodePoolKind {
    const EACH: [Self; 2] = [Self::ValuesOnEachTick, Self::MessagesHandedOn];

    /// The kind of the pool node `pool`.
    pub(crate) fn of(pool: &crate::core::graph::GraphNode) -> Self {
        if pool.input_values.get(HANDS_MESSAGES_ON_INPUT) == Some(&JsonValue::Bool(true)) {
            Self::MessagesHandedOn
        } else {
            Self::ValuesOnEachTick
        }
    }

    /// How a pool of this kind is run.
    pub(crate) fn process_execution(self) -> ProcessExecution {
        ProcessExecution::Continuous {
            interval_ms: match self {
                Self::ValuesOnEachTick => 0,
                Self::MessagesHandedOn => INTERVAL_MS_OF_THE_POOL_HANDING_MESSAGES_ON,
            },
        }
    }

    /// The pool that carries the island whose output is `source`.
    fn carrying(graph: &Graph, source: &OutputLinkPortRef) -> Self {
        let carries_a_value = || {
            the_pin_a_link_out_of_an_output_carries(graph, source.node_run_id(), source.port_name())
                .is_some_and(|pin| is_a_value_function_nodes_compute(&pin.pin_type))
        };
        if hands_a_message_on_unread(graph, source) && !carries_a_value() {
            Self::MessagesHandedOn
        } else {
            Self::ValuesOnEachTick
        }
    }
}

/// Whether a value of `pin_type` is one function nodes compute, a number or a record, rather than
/// a stream's picture, audio or other heavy message.
fn is_a_value_function_nodes_compute(pin_type: &PinType) -> bool {
    match message_kind_of(pin_type) {
        Some(DataChannelPayloadDescriptorKind::RecordsMessage) => true,
        Some(DataChannelPayloadDescriptorKind::ChannelsBlock) => {
            !matches!(pin_type, PinType::Audio {})
        }
        _ => false,
    }
}

/// Whether the output `source` hands on the message one of its node's inputs read.
fn hands_a_message_on_unread(graph: &Graph, source: &OutputLinkPortRef) -> bool {
    graph
        .traversal()
        .v(source.node_run_id())
        .first()
        .and_then(|node| {
            node.ports
                .outputs
                .iter()
                .find(|port| port.name == source.port_name())
        })
        .is_some_and(|port| the_input_an_output_takes_the_type_of(port).is_some())
}

const FUNCTION_NODE_POOL_SHORT_NAME: &str = "FunctionNodePool";

/// The import path the project's function node pool is registered under.
pub(crate) fn the_function_node_pool_type() -> Result<NodeClassImportPath> {
    NodeClassImportPath::new(FUNCTION_NODE_POOL_NODE_TYPE)
        .map_err(|refusal| Error::Configuration(refusal.to_string()))
}

/// Whether `node_type` is the project's function node pool.
pub(crate) fn is_the_function_node_pool_type(node_type: &NodeClassImportPath) -> bool {
    node_type.as_str() == FUNCTION_NODE_POOL_NODE_TYPE
}

/// The pool's descriptor with no ports, which `node_ports` fills: the ports
/// each carried island adds to the pool's node.
pub(crate) fn the_function_node_pool_descriptor(
    node_ports: Option<(&[PortInfo], &[PortInfo])>,
) -> Result<NodeDescriptor> {
    let mut descriptor = NodeDescriptor::new(
        NodeClassShortName::new(FUNCTION_NODE_POOL_SHORT_NAME)
            .map_err(|refusal| Error::Configuration(refusal.to_string()))?,
        the_function_node_pool_type()?,
        "Evaluates every function node island no reader of it can evaluate, and publishes each \
         island's output on a channel",
    );
    descriptor.node_kind = NodeKind::Process;
    if let Some((inputs, outputs)) = node_ports {
        descriptor.inputs = inputs
            .iter()
            .map(|port| {
                PortDescriptor::new(
                    &port.name,
                    &port.description,
                    true,
                    the_declaration_of_a_carry_of(port.pin.clone()),
                )
                .with_delivery_profile("newest")
            })
            .collect();
        descriptor.outputs = outputs
            .iter()
            .map(|port| {
                PortDescriptor::new(
                    &port.name,
                    &port.description,
                    false,
                    the_declaration_of_a_carry_of(port.pin.clone()),
                )
            })
            .collect();
    }
    Ok(descriptor)
}

/// Whether `link_id` carries an island into a reader that cannot evaluate it:
/// one that runs in the app process, which runs no node code, a shader node,
/// which the project's shader evaluator runs with no node code, or a class
/// driven manually, whose native half reads without the Python interpreter's
/// lock, fed an island that runs a node as Python; or into a setting its
/// reader reads at setup, which the engine reads in the reader's place.
pub(crate) fn needs_the_function_node_pool(graph: &Graph, link_id: &LinkUniqueId) -> bool {
    graph.traversal().e(link_id).first().is_some_and(|link| {
        the_function_node_pool_evaluates_an_island_from_into(
            graph,
            link.source().node_run_id(),
            link.to_port(),
        )
    })
}

/// Whether a link from `source_id` into `to` carries an island the project's function node pool
/// evaluates, as [`needs_the_function_node_pool`] judges a link already made.
pub(crate) fn the_function_node_pool_evaluates_an_island_from_into(
    graph: &Graph,
    source_id: &NodeRunId,
    to: &InputLinkPortRef,
) -> bool {
    let reader_id = to.node_run_id();
    if !runs_inside_the_read_of_each_node_it_feeds(graph, source_id)
        || runs_inside_the_read_of_each_node_it_feeds(graph, reader_id)
    {
        return false;
    }
    let Some(reader) = graph.traversal().v(reader_id).first() else {
        return false;
    };
    if matches!(reader.node_kind(), Some(NodeKind::Function { .. })) {
        return false;
    }
    if reader.node_kind() == Some(NodeKind::Shader)
        || graph.is_a_setting_whose_wire_the_engine_reads(reader_id, to.port_name())
    {
        return true;
    }
    let node_types = graph.node_types_this_project_resolves();
    let runs_in_the_app_process = !reader.has::<OutOfProcessLinkWiringComponent>()
        && node_types.is_a_natively_compiled_node_type(&reader.node_type);
    let is_driven_manually = node_types.the_execution_a_described_class_declares(&reader.node_type)
        == Some(ProcessExecution::Manual);
    runs_in_the_app_process
        || (is_driven_manually && the_island_upstream_of_runs_a_node_as_python(graph, source_id))
}

/// Whether `island_output_node` or any function node it reads runs as Python.
fn the_island_upstream_of_runs_a_node_as_python(
    graph: &Graph,
    island_output_node: &NodeRunId,
) -> bool {
    let mut reached = std::collections::HashSet::new();
    let mut to_follow = vec![island_output_node.clone()];
    while let Some(following) = to_follow.pop() {
        if !reached.insert(following.clone()) {
            continue;
        }
        let runs_as_python = graph.traversal().v(&following).first().is_some_and(|node| {
            graph
                .node_types_this_project_resolves()
                .descriptor(&node.node_type)
                .is_some_and(|descriptor| descriptor.function_node_runs_as_python)
        });
        if runs_as_python {
            return true;
        }
        to_follow.extend(
            graph
                .traversal()
                .e(())
                .iter()
                .filter(|link| link.to_port().node_run_id() == &following)
                .map(|link| link.source().node_run_id().clone())
                .filter(|upstream| runs_inside_the_read_of_each_node_it_feeds(graph, upstream)),
        );
    }
    false
}

/// The project's pool node of `kind`, if it has one.
pub(crate) fn the_function_node_pool_of(
    graph: &Graph,
    kind: FunctionNodePoolKind,
) -> Option<NodeRunId> {
    graph
        .traversal()
        .v(())
        .iter()
        .find(|node| {
            is_the_function_node_pool_type(&node.node_type)
                && FunctionNodePoolKind::of(node) == kind
        })
        .map(|node| node.id.clone())
}

/// Carry each link of `links_to_add` whose reader cannot evaluate its island through the
/// project's function node pool of its kind, adding that pool when the project has none; the
/// carries handed to each pool already running, which its helper takes without a restart.
pub(crate) fn carry_each_island_its_reader_cannot_evaluate_through_the_function_node_pool(
    graph: &mut Graph,
    nodes_to_add: &mut Vec<NodeRunId>,
    links_to_add: &mut Vec<LinkUniqueId>,
) -> Result<Vec<CarriesHandedToTheRunningFunctionNodePool>> {
    let carried: Vec<(LinkUniqueId, FunctionNodePoolKind)> = links_to_add
        .iter()
        .filter(|link_id| needs_the_function_node_pool(graph, link_id))
        .filter_map(|link_id| {
            let link = graph.traversal().e(link_id).first()?;
            Some((
                link_id.clone(),
                FunctionNodePoolKind::carrying(graph, link.source()),
            ))
        })
        .collect();
    let mut handed_to_a_running_pool = Vec::new();
    for kind in FunctionNodePoolKind::EACH {
        let carried_by_this_pool: Vec<LinkUniqueId> = carried
            .iter()
            .filter(|(_, carried_by)| *carried_by == kind)
            .map(|(link_id, _)| link_id.clone())
            .collect();
        if !carried_by_this_pool.is_empty() {
            handed_to_a_running_pool.extend(carry_links_through_the_pool_of_kind(
                graph,
                kind,
                carried_by_this_pool,
                nodes_to_add,
                links_to_add,
            )?);
        }
    }
    Ok(handed_to_a_running_pool)
}

/// Carry each link of `carried` through the project's pool of `kind`, adding it when the project
/// has none; the carries handed to it when it is already running.
fn carry_links_through_the_pool_of_kind(
    graph: &mut Graph,
    kind: FunctionNodePoolKind,
    carried: Vec<LinkUniqueId>,
    nodes_to_add: &mut Vec<NodeRunId>,
    links_to_add: &mut Vec<LinkUniqueId>,
) -> Result<Option<CarriesHandedToTheRunningFunctionNodePool>> {
    let mut the_running_pool_before_the_carries = None;
    let pool_id = match the_function_node_pool_of(graph, kind) {
        Some(running_pool) if !nodes_to_add.contains(&running_pool) => {
            the_running_pool_before_the_carries =
                graph.traversal().v(&running_pool).first().map(|pool| {
                    (
                        pool.ports.clone(),
                        pool.input_values
                            .get(FUNCTION_NODE_POOL_CARRIES_INPUT)
                            .cloned(),
                    )
                });
            running_pool
        }
        Some(pool_being_added) => pool_being_added,
        None => {
            let mut input_values = serde_json::json!({ FUNCTION_NODE_POOL_CARRIES_INPUT: [] });
            if kind == FunctionNodePoolKind::MessagesHandedOn {
                input_values[HANDS_MESSAGES_ON_INPUT] = JsonValue::Bool(true);
            }
            let pool_id = graph
                .traversal_mut()
                .add_v(NodeSpec::new(the_function_node_pool_type()?, input_values))?
                .first()
                .ok_or_else(|| {
                    Error::GraphError("the function node pool could not be added".to_string())
                })?
                .id
                .clone();
            nodes_to_add.push(pool_id.clone());
            pool_id
        }
    };
    let mut halves_through_the_pool = Vec::with_capacity(carried.len() * 2);
    for link_id in carried {
        let (into_the_pool, out_of_the_pool) =
            carry_one_link_through_the_pool(graph, &pool_id, &link_id)?;
        links_to_add.retain(|queued| queued != &link_id);
        links_to_add.push(into_the_pool.clone());
        links_to_add.push(out_of_the_pool.clone());
        halves_through_the_pool.extend([into_the_pool, out_of_the_pool]);
    }
    let Some((ports_before_the_carries, carries_held_before)) = the_running_pool_before_the_carries
    else {
        return Ok(None);
    };
    Ok(Some(CarriesHandedToTheRunningFunctionNodePool {
        pool: pool_id,
        ports_before_the_carries,
        carries_held_before,
        halves_through_the_pool,
    }))
}

/// Replace `link_id` with a link from its island into a new input of the pool
/// and a link from the matching new output of the pool into its reader. A
/// carry into an input its reader is first built with is written as the pool sets up too, so
/// its reader, set up after the pool, is built with what the island computes.
fn carry_one_link_through_the_pool(
    graph: &mut Graph,
    pool_id: &NodeRunId,
    link_id: &LinkUniqueId,
) -> Result<(LinkUniqueId, LinkUniqueId)> {
    let (source, destination) = {
        let link = graph
            .traversal()
            .e(link_id)
            .first()
            .ok_or_else(|| Error::LinkNotFound(link_id.to_string()))?;
        (link.source().clone(), link.to_port().clone())
    };
    let hands_a_message_on_unread = hands_a_message_on_unread(graph, &source);
    let feeds_an_input_its_reader_is_first_built_with = graph
        .is_an_input_its_node_is_first_built_with(
            destination.node_run_id(),
            destination.port_name(),
        );
    let pin =
        the_pin_a_link_out_of_an_output_carries(graph, source.node_run_id(), source.port_name());
    let written_as = if !hands_a_message_on_unread
        && pin.as_ref().is_some_and(|pin| {
            message_kind_of(&pin.pin_type) == Some(DataChannelPayloadDescriptorKind::RecordsMessage)
        }) {
        CARRY_WRITTEN_AS_A_RECORD
    } else {
        CARRY_HANDED_ON_AS_A_MESSAGE
    };
    let pool = graph
        .traversal_mut()
        .v(pool_id)
        .first_mut()
        .ok_or_else(|| Error::NodeNotFound(pool_id.to_string()))?;
    let carry_number = pool.ports.inputs.len();
    let pool_input_port = format!("island_{carry_number}");
    let pool_output_port = format!("island_{carry_number}_output");
    let description = format!(
        "carries `{}`.`{}` to `{}`.`{}`",
        source.node_run_id(),
        source.port_name(),
        destination.node_run_id(),
        destination.port_name()
    );
    let input_descriptor = PortDescriptor::new(
        &pool_input_port,
        &description,
        true,
        the_declaration_of_a_carry_of(pin.clone()),
    )
    .with_delivery_profile("newest");
    let output_descriptor = PortDescriptor::new(
        &pool_output_port,
        &description,
        false,
        the_declaration_of_a_carry_of(pin),
    );
    pool.ports.inputs.push(PortInfo::from(&input_descriptor));
    pool.ports.outputs.push(PortInfo::from(&output_descriptor));
    let mut carry = serde_json::Map::from_iter([
        (
            "input_port".to_owned(),
            JsonValue::String(pool_input_port.clone()),
        ),
        (
            CARRY_OUTPUT_PORT_KEY.to_owned(),
            JsonValue::String(pool_output_port.clone()),
        ),
    ]);
    carry.insert(
        CARRY_WRITTEN_AS_KEY.to_owned(),
        JsonValue::String(written_as.to_owned()),
    );
    if feeds_an_input_its_reader_is_first_built_with {
        carry.insert(CARRY_WRITTEN_AT_SETUP_KEY.to_owned(), JsonValue::Bool(true));
    }
    let mut every_carry = every_carry_of(pool);
    every_carry.push(JsonValue::Object(carry));
    pool.set_input_value(
        FUNCTION_NODE_POOL_CARRIES_INPUT,
        Some(JsonValue::Array(every_carry)),
    );

    graph.traversal_mut().e(link_id).drop();
    let into_the_pool = add_a_link_carrying(
        graph,
        source,
        InputLinkPortRef::new(pool_id, &pool_input_port),
        link_id,
    )?;
    let out_of_the_pool = add_a_link_carrying(
        graph,
        OutputLinkPortRef::new(pool_id, &pool_output_port),
        destination,
        link_id,
    )?;
    Ok((into_the_pool, out_of_the_pool))
}

fn add_a_link_carrying(
    graph: &mut Graph,
    from: OutputLinkPortRef,
    to: InputLinkPortRef,
    carried_link_id: &LinkUniqueId,
) -> Result<LinkUniqueId> {
    let link = graph
        .traversal_mut()
        .add_e(from.clone(), to.clone())
        .first_mut()
        .ok_or_else(|| {
            Error::InvalidLink(format!(
                "`{from}` → `{to}` could not be added to carry `{carried_link_id}` through the \
             function node pool"
            ))
        })?;
    link.insert_component_without_rendering_it(LinkCarriedThroughTheFunctionNodePoolComponent {
        carried_link_id: carried_link_id.clone(),
    });
    Ok(link.id.clone())
}

/// The links `link_id` was carried as through the pool; `link_id` alone when
/// the graph still holds it.
pub(crate) fn the_links_a_link_is_wired_as(
    graph: &Graph,
    link_id: &LinkUniqueId,
) -> Vec<LinkUniqueId> {
    if graph.traversal().e(link_id).first().is_some() {
        return vec![link_id.clone()];
    }
    graph
        .traversal()
        .e(())
        .iter()
        .filter(|link| {
            link.get::<LinkCarriedThroughTheFunctionNodePoolComponent>()
                .is_some_and(|carried| &carried.carried_link_id == link_id)
        })
        .map(|link| link.id.clone())
        .collect()
}

/// One link the graph carries through the function node pool, beside the two
/// links it is wired as.
pub(crate) struct LinkCarriedThroughTheFunctionNodePool<'graph> {
    /// The link as the graph was given it.
    pub(crate) carried_link_id: LinkUniqueId,
    /// The link from the island into an input of the pool.
    pub(crate) into_the_function_node_pool: &'graph Link,
    /// The link from the matching output of the pool into the reader.
    pub(crate) out_of_the_function_node_pool: &'graph Link,
}

/// Each link `graph` carries through its function node pool, in the order
/// the graph holds the first of its two links; one missing either link is
/// left out.
pub(crate) fn the_links_carried_through_the_function_node_pool_of(
    graph: &Graph,
) -> Vec<LinkCarriedThroughTheFunctionNodePool<'_>> {
    let is_a_function_node_pool = |node_id: &NodeRunId| {
        graph
            .traversal()
            .v(node_id)
            .first()
            .is_some_and(|node| is_the_function_node_pool_type(&node.node_type))
    };
    let mut halves_of_each_carried_link: Vec<(LinkUniqueId, Option<&Link>, Option<&Link>)> =
        Vec::new();
    for link in graph.traversal().e(()).iter() {
        let Some(carried) = link.get::<LinkCarriedThroughTheFunctionNodePoolComponent>() else {
            continue;
        };
        let index = match halves_of_each_carried_link
            .iter()
            .position(|(held, _, _)| held == &carried.carried_link_id)
        {
            Some(index) => index,
            None => {
                halves_of_each_carried_link.push((carried.carried_link_id.clone(), None, None));
                halves_of_each_carried_link.len() - 1
            }
        };
        let (_, into_the_pool, out_of_the_pool) = &mut halves_of_each_carried_link[index];
        if is_a_function_node_pool(link.source().node_run_id()) {
            *out_of_the_pool = Some(link);
        } else {
            *into_the_pool = Some(link);
        }
    }
    halves_of_each_carried_link
        .into_iter()
        .filter_map(|(carried_link_id, into_the_pool, out_of_the_pool)| {
            Some(LinkCarriedThroughTheFunctionNodePool {
                carried_link_id,
                into_the_function_node_pool: into_the_pool?,
                out_of_the_function_node_pool: out_of_the_pool?,
            })
        })
        .collect()
}

/// What a carry of `pin` declares on each of its two ports: exactly the pin the link it carries
/// carries, or any type while its graph has not settled one.
fn the_declaration_of_a_carry_of(pin: Option<ResolvedPin>) -> PinDeclaration {
    match pin {
        Some(ResolvedPin { pin_type, flow }) => PinDeclaration {
            flow,
            ..PinDeclaration::exactly(pin_type)
        },
        None => PinDeclaration {
            pin_type: DeclaredPinType::Any,
            flow: crate::core::descriptors::PinFlow::Stream,
            annotations: PinAnnotations::default(),
            former_names: Vec::new(),
            may_be_unset: false,
        },
    }
}

#[cfg(test)]
mod carries_handed_to_the_running_pool_tests;
#[cfg(test)]
pub(crate) mod tests;
