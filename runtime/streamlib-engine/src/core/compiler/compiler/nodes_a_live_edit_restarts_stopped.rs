// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The running nodes a live edit restarts, stopped and unwired for the compile to build them again.

use std::sync::Arc;

use parking_lot::{Mutex, RwLock};

use super::graph_written_between_the_runs_of_its_nodes::{
    the_nodes_these_links_are_wired_at, write_the_graph_between_the_runs_of,
};
use crate::core::NodeRunId;
use crate::core::compiler::compilation_plan::CompilationPlan;
use crate::core::compiler::compiler_ops::running_node_restart::{
    RunningNodesALiveEditRestarts, forget_the_build_of_each_node_restarted,
    hold_each_link_to_wire_again_as_pending, unwire_each_link_of_the_nodes_restarted,
};
use crate::core::compiler::node_thread_shutdown::{
    AbandonedNodeThreadStillRunning, NodeDisplayNameAndId, NodeThreadJoinBudgets,
    stop_node_threads_signaling_every_thread_before_joining_any,
};
use crate::core::context::RuntimeContext;
use crate::core::error::Result;
use crate::core::graph::Graph;

/// Unwire every link of the nodes a live edit restarts, stop their threads, and
/// forget their builds, so the compile builds them again, a shader node in the
/// place it takes in the islands now; the nodes an abandoned thread still runs. Such a
/// node, abandoned by this stop or an earlier one, is left unbuilt, its links
/// with it, since that thread still writes the node's state.
pub(super) fn stop_each_node_restarted(
    graph_arc: &Arc<RwLock<Graph>>,
    runtime_ctx: &Arc<RuntimeContext>,
    abandoned_node_threads: &Mutex<Vec<AbandonedNodeThreadStillRunning>>,
    nodes_restarted: &RunningNodesALiveEditRestarts,
    plan: &mut CompilationPlan,
) -> Result<Vec<NodeDisplayNameAndId>> {
    if nodes_restarted.is_empty() {
        return Ok(Vec::new());
    }
    if !nodes_restarted.nodes.is_empty() {
        tracing::info!(
            "Restarting {} running node(s) a live edit rebuilds",
            nodes_restarted.nodes.len()
        );
    }
    unwire_each_link_of_the_nodes_restarted(
        &mut write_the_graph_between_the_runs_of(graph_arc, |graph| {
            the_nodes_these_links_are_wired_at(graph, &nodes_restarted.links)
        }),
        nodes_restarted,
    )?;
    stop_node_threads_signaling_every_thread_before_joining_any(
        graph_arc,
        runtime_ctx.loaded_project_identity(),
        &nodes_restarted.nodes,
        NodeThreadJoinBudgets::ENGINE_CHOSEN,
        || runtime_ctx.this_projects_shutdown_escalation().is_forced(),
        runtime_ctx.this_projects_teardown_progress_note(),
        abandoned_node_threads,
    );
    let still_held_by_an_abandoned_thread = the_restarted_nodes_an_abandoned_thread_still_runs(
        abandoned_node_threads,
        &nodes_restarted.nodes,
    );
    let abandoned_node_ids: Vec<NodeRunId> = still_held_by_an_abandoned_thread
        .iter()
        .map(|node| node.node_run_id.clone())
        .collect();
    let mut graph = graph_arc.write();
    plan.leave_unbuilt_each_node_and_unwired_each_of_its_links(&graph, &abandoned_node_ids);
    let rebuilt_node_ids: Vec<NodeRunId> = nodes_restarted
        .nodes
        .iter()
        .filter(|node_id| !abandoned_node_ids.contains(node_id))
        .cloned()
        .collect();
    forget_the_build_of_each_node_restarted(&mut graph, &rebuilt_node_ids);
    hold_each_link_to_wire_again_as_pending(&mut graph, nodes_restarted, &plan.links_to_add);
    Ok(still_held_by_an_abandoned_thread)
}

/// Each of `node_ids` whose thread, abandoned by this compile or an earlier
/// one, has not returned. Such a node keeps no thread handle, so a stop finds
/// nothing to abandon, yet its old thread still writes its state.
pub(super) fn the_restarted_nodes_an_abandoned_thread_still_runs(
    abandoned_node_threads: &Mutex<Vec<AbandonedNodeThreadStillRunning>>,
    node_ids: &[NodeRunId],
) -> Vec<NodeDisplayNameAndId> {
    let mut abandoned = abandoned_node_threads.lock();
    abandoned.retain(|thread| !thread.join_handle.is_finished());
    let mut still_running: Vec<NodeDisplayNameAndId> = Vec::new();
    for thread in abandoned.iter() {
        if node_ids.contains(&thread.node.node_run_id) && !still_running.contains(&thread.node) {
            still_running.push(thread.node.clone());
        }
    }
    still_running
}
