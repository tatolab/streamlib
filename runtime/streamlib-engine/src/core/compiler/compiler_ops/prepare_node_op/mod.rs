// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::core::error::{Error, Result};
use crate::core::graph::{
    Graph, GraphNodeWithComponents, NodeReadyBarrierComponent, NodeReadyBarrierHandle, NodeRunId,
    ShutdownChannelComponent, StateComponent, StepProgressOfOneNodeComponent,
};
use crate::core::nodes::NodeState;
use crate::core::pubsub::LoadedProjectIdentity;

pub(crate) fn prepare_node(
    graph: &mut Graph,
    proc_id: &NodeRunId,
    the_project_the_node_belongs_to: &LoadedProjectIdentity,
) -> Result<NodeReadyBarrierHandle> {
    let node_mut = graph
        .traversal_mut()
        .v(proc_id)
        .first_mut()
        .ok_or_else(|| Error::NodeNotFound(format!("Node '{}' not found", proc_id)))?;

    let (barrier_component, barrier_handle) = NodeReadyBarrierComponent::new();

    node_mut.insert(barrier_component);
    node_mut.insert(ShutdownChannelComponent::new());
    node_mut.insert_component_without_rendering_it(StepProgressOfOneNodeComponent::default());

    // Transitioned, never re-inserted: `add_v` attached the state when the node
    // was added, and a fresh component would strand every waiter already
    // holding the old one.
    if let Some(state) = node_mut.get::<StateComponent>() {
        state.publish_each_change_as_a_node_of(
            proc_id.clone(),
            the_project_the_node_belongs_to.clone(),
        );
        state.transition_to(NodeState::Idle);
    }

    tracing::debug!("[{}] Infrastructure components attached", proc_id);
    Ok(barrier_handle)
}
