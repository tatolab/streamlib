// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Committing a live graph change: compiled on a comp a commit builds, and otherwise handed to
//! the graph it holds to read and edit at once.

use std::collections::HashSet;
use std::sync::Arc;

use super::LiveCommitContext;
use crate::core::compiler::{ACommitFailed, Compiler, WhatTheHeldCommitFound};
use crate::core::graph::{
    GraphEdgeWithComponents, GraphNodeWithComponents, LinkUniqueId, NodeInstanceComponent,
    NodeRunId, PendingDeletionComponent, WhyTheNodeLeaves,
};
use crate::core::logging::carrying_this_threads_project_log_route_entry;
use crate::core::runtime::tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock;
use crate::core::{Error, Result};

pub(super) async fn commit_live_graph_change(
    compiler: &Arc<Compiler>,
    live: LiveCommitContext,
) -> Result<()> {
    let Some(runtime_ctx) = live else {
        if !compiler.the_transaction_is_held_for_one_commit() {
            take_out_now_each_node_and_link_pending_deletion_no_commit_builds(compiler);
        }
        return Ok(());
    };
    let compiler = Arc::clone(compiler);
    run_on_a_blocking_thread(move || compiler.commit(&runtime_ctx)).await?
}

/// Tell each reactive node of `compiler`'s graph its beat inbound links again, on one of the
/// engine's blocking threads, once a failed commit's edits were taken back: its compile told
/// them off the graph it proposed, and they follow the graph the take-back left.
pub(super) async fn tell_the_reactive_nodes_their_beat_inbound_links_after_a_take_back(
    compiler: &Arc<Compiler>,
    live: LiveCommitContext,
) {
    let Some(runtime_ctx) = live else {
        return;
    };
    let compiler = Arc::clone(compiler);
    let told = run_on_a_blocking_thread(move || {
        tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock(
            compiler.graph_lock(),
            compiler.the_turn_of_each_telling_of_the_places_on_the_beat(),
            &runtime_ctx.project_clock,
        );
    })
    .await;
    if let Err(refusal) = told {
        tracing::warn!(
            "the reactive nodes were not told their beat inbound links again: {refusal}"
        );
    }
}

/// Run `work` on one of the engine's blocking threads, carrying this thread's project log
/// route; refused when its task does not finish.
async fn run_on_a_blocking_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(carrying_this_threads_project_log_route_entry(work))
        .await
        .map_err(|join_failure| {
            Error::Runtime(format!(
                "the graph change's task on a blocking thread did not finish: {join_failure}"
            ))
        })
}

/// Compile the graph edits held for one commit, releasing the compiler's hold in the turn the
/// commit holds, so no other commit takes them first: on a project no commit builds, released
/// and handled as [`commit_live_graph_change`] handles a change there. Either says when it
/// found the hold taken back, and then compiled nothing.
pub(super) async fn commit_the_graph_edits_held_for_one_commit(
    compiler: &Arc<Compiler>,
    live: LiveCommitContext,
) -> std::result::Result<WhatTheHeldCommitFound, ACommitFailed> {
    let Some(runtime_ctx) = live else {
        if !compiler.release_the_transaction_held_for_one_commit() {
            return Ok(WhatTheHeldCommitFound::TheHoldTakenBack);
        }
        return commit_live_graph_change(compiler, None)
            .await
            .map(|()| WhatTheHeldCommitFound::TheHold)
            .map_err(|refusal| ACommitFailed {
                refusal,
                after_changing_what_runs: false,
            });
    };
    let compiler = Arc::clone(compiler);
    run_on_a_blocking_thread(move || {
        compiler.commit_releasing_the_hold_for_one_commit(&runtime_ctx)
    })
    .await
    .map_err(|refusal| ACommitFailed {
        refusal,
        after_changing_what_runs: true,
    })?
}

/// On a project no commit builds, a stopped one or one not started, take each node and link
/// pending deletion out of the graph now, with every operation logged for it: the graph it holds
/// to read and edit then shows the removal, and the UUID and name it held are free again.
fn take_out_now_each_node_and_link_pending_deletion_no_commit_builds(compiler: &Compiler) {
    compiler.scope(|this_comps_graph, tx| {
        let links_pending_deletion: HashSet<LinkUniqueId> = this_comps_graph
            .traversal()
            .e(())
            .iter()
            .filter(|link| link.has::<PendingDeletionComponent>())
            .map(|link| link.id.clone())
            .collect();
        let nodes_pending_deletion: HashSet<NodeRunId> = this_comps_graph
            .traversal()
            .v(())
            .iter()
            .filter(|node| {
                node.has::<PendingDeletionComponent>() && !node.has::<NodeInstanceComponent>()
            })
            .map(|node| node.id.clone())
            .collect();
        tx.retract_every_operation_naming(&nodes_pending_deletion, &links_pending_deletion);
        for link_id in &links_pending_deletion {
            this_comps_graph.traversal_mut().e(link_id).drop();
        }
        for node_run_id in &nodes_pending_deletion {
            if !this_comps_graph.drop_the_node(node_run_id, WhyTheNodeLeaves::Removed) {
                tracing::warn!("`{node_run_id}`, pending deletion, was not dropped from the graph");
            }
        }
    });
}
