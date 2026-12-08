// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node's metrics take the loss counts its first wired link notes, even when
//! the timings it reports were given a place in its metrics first.

use super::*;
use crate::core::graph::{LossCountsOfPortsInThisProcess, NodeLossCounts, NodeMetrics};
use crate::iceoryx2::HelperPlacedNodeLossCounts;

/// Fail-without-fix: skip noting loss counts on metrics that already exist,
/// and a node in this process, whose timings are placed in its metrics at
/// spawn, never shows a loss on any link.
#[test]
fn the_first_links_loss_counts_land_on_metrics_its_timings_were_placed_in_first() {
    let mut graph = Graph::new();
    let node_id: NodeRunId = add_mock_output_only(&mut graph).as_str().into();

    let timings = node_timings_reported_in_this_process_on_graph_node(&mut graph, &node_id)
        .expect("the graph holds the node");
    let first_links = Arc::new(HelperPlacedNodeLossCounts::default());
    insert_loss_counts_on_graph_node_once(
        &mut graph,
        &node_id,
        NodeLossCounts::CountedInItsHelperProcess(Arc::clone(&first_links)),
    );
    insert_loss_counts_on_graph_node_once(
        &mut graph,
        &node_id,
        NodeLossCounts::CountedByPortsInThisProcess(LossCountsOfPortsInThisProcess::default()),
    );

    let node = graph.traversal().v(&node_id).first().expect("the node");
    let metrics = node.get::<NodeMetrics>().expect("its metrics");
    assert!(
        matches!(
            &metrics.loss_counts,
            NodeLossCounts::CountedInItsHelperProcess(noted) if Arc::ptr_eq(noted, &first_links)
        ),
        "the first link's counts are kept and the second's are not"
    );
    assert!(
        Arc::ptr_eq(
            metrics
                .timings_reported_in_this_process
                .as_ref()
                .expect("the timings stay placed"),
            &timings
        ),
        "noting loss counts keeps the timings placed before them"
    );
}
