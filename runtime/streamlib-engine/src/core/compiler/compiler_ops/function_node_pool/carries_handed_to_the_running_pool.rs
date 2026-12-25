// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The carries a commit hands the project's function node pools while they run: each pool's
//! helper takes them before the links into and out of their ports are wired, and a refusal
//! leaves every pool agreeing with its helper.

use parking_lot::RwLock;
use serde_json::Value as JsonValue;

use super::{FUNCTION_NODE_POOL_CARRIES_INPUT, every_carry_of, the_function_node_pool_descriptor};
use crate::core::compiler::compiler_ops::node_interpreter_spawn_host::NodeInterpreterSpawnHost;
use crate::core::error::{Error, Result};
use crate::core::graph::{
    Graph, GraphNodePorts, GraphNodeWithComponents, LinkUniqueId, NodeInstanceComponent, NodeRunId,
};

/// The carries a commit made through the project's running pool, beside what the pool held
/// before them, which a refusal puts back.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CarriesHandedToTheRunningFunctionNodePool {
    pub(crate) pool: NodeRunId,
    pub(crate) ports_before_the_carries: GraphNodePorts,
    /// The carries the pool named before them; `None` when it named none.
    pub(crate) carries_held_before: Option<JsonValue>,
    /// The links into and out of the pool each carried link is wired as.
    pub(crate) halves_through_the_pool: Vec<LinkUniqueId>,
}

/// Hand the helper of each running pool every carry the pool now names, so it reads and writes
/// the new ones from its next `process` on, before the commit wires their links; refused when a
/// helper refuses them. A refusal takes the links through every pool's new ports out, and puts
/// back the ports and config of the pool that refused and of each not handed its carries yet. A
/// pool whose helper took its carries keeps their ports, unlinked, since the helper holds them.
pub(crate) fn hand_each_running_function_node_pool_its_carries(
    graph: &RwLock<Graph>,
    carries_of_each_pool: &[CarriesHandedToTheRunningFunctionNodePool],
) -> Result<()> {
    for (pools_that_took_theirs, carries) in carries_of_each_pool.iter().enumerate() {
        if let Err(refusal) = the_pool_takes_its_carries(graph, &carries.pool) {
            take_back_what_a_refused_commit_carried(
                &mut graph.write(),
                carries_of_each_pool,
                pools_that_took_theirs,
            );
            return Err(refusal);
        }
    }
    Ok(())
}

/// Take back the carries of a commit a pool refused, the first `pools_that_took_theirs` of
/// `carries_of_each_pool` having taken theirs.
pub(super) fn take_back_what_a_refused_commit_carried(
    graph: &mut Graph,
    carries_of_each_pool: &[CarriesHandedToTheRunningFunctionNodePool],
    pools_that_took_theirs: usize,
) {
    for carries in carries_of_each_pool {
        take_the_links_through_its_new_ports_out(graph, carries);
    }
    for carries in &carries_of_each_pool[pools_that_took_theirs..] {
        put_the_ports_and_config_of_the_pool_back(graph, carries);
    }
}

fn the_pool_takes_its_carries(graph: &RwLock<Graph>, pool: &NodeRunId) -> Result<()> {
    let (instance, descriptor, every_carry) = {
        let graph = graph.read();
        let node = graph
            .traversal()
            .v(pool)
            .first()
            .ok_or_else(|| Error::NodeNotFound(pool.to_string()))?;
        let instance = node
            .get::<NodeInstanceComponent>()
            .map(|instance| instance.0.clone())
            .ok_or_else(|| {
                Error::Runtime(format!(
                    "the running function node pool `{pool}` has no instance"
                ))
            })?;
        let descriptor =
            the_function_node_pool_descriptor(Some((&node.ports.inputs, &node.ports.outputs)))?;
        (instance, descriptor, JsonValue::Array(every_carry_of(node)))
    };
    let mut instance = instance.lock();
    let host = instance
        .as_any_mut()
        .downcast_mut::<NodeInterpreterSpawnHost>()
        .ok_or_else(|| {
            Error::Runtime(format!(
                "the running function node pool `{pool}` does not run in a helper process"
            ))
        })?;
    host.hand_the_running_function_node_pool_its_carries(descriptor, every_carry)
}

fn take_the_links_through_its_new_ports_out(
    graph: &mut Graph,
    carries: &CarriesHandedToTheRunningFunctionNodePool,
) {
    for half in &carries.halves_through_the_pool {
        graph.traversal_mut().e(half).drop();
    }
}

fn put_the_ports_and_config_of_the_pool_back(
    graph: &mut Graph,
    carries: &CarriesHandedToTheRunningFunctionNodePool,
) {
    if let Some(pool) = graph.traversal_mut().v(&carries.pool).first_mut() {
        pool.ports = carries.ports_before_the_carries.clone();
        pool.set_input_value(
            FUNCTION_NODE_POOL_CARRIES_INPUT,
            carries.carries_held_before.clone(),
        );
    }
}
