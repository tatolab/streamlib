// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A compile's part in a failed node: one it is asked to make anew, and one an input or a link
//! of which the compile changes, is stopped, its links unwired and its build forgotten, then built
//! and wired again by the same compile, through the restart a live edit makes of running nodes,
//! while every other node keeps running.

use super::{CompilationPlan, this_link_is_already_wired_or_awaiting_its_helpers_answer};
use crate::core::compiler::compiler_ops::running_node_restart::RunningNodesALiveEditRestarts;
use crate::core::graph::{Graph, GraphNodeWithComponents, LinkUniqueId, NodeRunId, StateComponent};
use crate::core::nodes::NodeState;

/// The failed nodes `plan` makes anew in place, and the links rewired with them: each node it was
/// asked to make anew and each end of `links_changed`, a link the compile adds or removes, that
/// is failed for a cause an edit makes anew and that the compile neither adds nor removes, with
/// each of its links the compile neither adds nor removes that is wired or awaits its far side's
/// answer.
pub(super) fn the_failed_nodes_a_compile_makes_anew(
    graph: &Graph,
    plan: &CompilationPlan,
    links_changed: &[LinkUniqueId],
) -> RunningNodesALiveEditRestarts {
    let ends_of_the_links_changed = links_changed.iter().flat_map(|link_id| {
        graph
            .traversal()
            .e(link_id)
            .first()
            .map(|link| {
                [
                    link.source().node_run_id().clone(),
                    link.to_port().node_run_id().clone(),
                ]
            })
            .into_iter()
            .flatten()
    });
    let mut made_anew = RunningNodesALiveEditRestarts::default();
    for node_run_id in plan
        .failed_nodes_to_make_anew
        .iter()
        .cloned()
        .chain(ends_of_the_links_changed)
    {
        if made_anew.nodes.contains(&node_run_id)
            || plan.nodes_to_add.contains(&node_run_id)
            || plan.node_ids_to_remove().contains(&node_run_id)
            || !is_failed_for_a_cause_an_edit_makes_anew(graph, &node_run_id)
        {
            continue;
        }
        let links_rewired = graph
            .traversal()
            .v(&node_run_id)
            .in_e()
            .iter()
            .chain(graph.traversal().v(&node_run_id).out_e().iter())
            .filter(|link| {
                !plan.links_to_add.contains(&link.id)
                    && !plan.links_to_remove.contains(&link.id)
                    && this_link_is_already_wired_or_awaiting_its_helpers_answer(link)
            })
            .map(|link| link.id.clone())
            .collect::<Vec<_>>();
        for link_id in links_rewired {
            if !made_anew.links.contains(&link_id) {
                made_anew.links.push(link_id);
            }
        }
        made_anew.nodes.push(node_run_id);
    }
    made_anew
}

/// Whether the node `node_run_id` of `graph` is failed for a cause an edit makes anew.
fn is_failed_for_a_cause_an_edit_makes_anew(graph: &Graph, node_run_id: &NodeRunId) -> bool {
    let Some(state) = graph
        .traversal()
        .v(node_run_id)
        .first()
        .and_then(|node| node.get::<StateComponent>())
    else {
        return false;
    };
    let state = state.clone_inner();
    state.current() == NodeState::Error
        && state
            .failure()
            .is_some_and(|failure| failure.cause.is_made_anew_by_an_edit())
}
