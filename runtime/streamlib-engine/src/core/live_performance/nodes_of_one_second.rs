// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The nodes of a graph and what each did in one second, read off once.

use std::time::Duration;

use streamlib_ipc_types::RunsOfANodeInOneSecond;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    HowAMeasuredNodeRunsOnTheWire, MeasuredNodeOnTheWire, MeasuredNodesOnTheWire,
    NodesOfOneSecondOnTheWire,
};

use super::lists_seconds_name::WhatASecondLists;
use super::{the_end_of_the_second_last_ended_by, the_name_and_comp_of};
use crate::core::compiler::compiler_ops::function_node_island::runs_inside_the_read_of_each_node_it_feeds;
use crate::core::compiler::compiler_ops::shader_node_island::was_placed_fused_into_the_island_of_another;
use crate::core::execution::ProcessExecution;
use crate::core::graph::display_view_of_a_viewer::is_a_node_type_the_runtime_runs_for_itself;
use crate::core::graph::{Graph, GraphNode, GraphNodeWithComponents, NodeMetrics};

/// The nodes of a graph.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct NodesListed(pub(super) Vec<MeasuredNodeOnTheWire>);

impl WhatASecondLists for NodesListed {
    type List = MeasuredNodesOnTheWire;

    fn lists_the_same_as(&self, list: &MeasuredNodesOnTheWire) -> bool {
        self.0 == list.nodes
    }

    fn numbered(self, node_list: u64) -> MeasuredNodesOnTheWire {
        MeasuredNodesOnTheWire {
            node_list,
            nodes: self.0,
        }
    }
}

/// The nodes of a graph and what each did in one second.
#[derive(Debug, Default)]
pub(crate) struct NodesOfOneSecond {
    pub(super) listed: NodesListed,
    pub(super) did: NodesOfOneSecondOnTheWire,
}

impl NodesOfOneSecond {
    /// Read off what `graph`'s nodes did in the second that ended last at
    /// `measured_at_monotonic_ns`. A node the runtime runs for itself is left out.
    pub(crate) fn read_off(graph: &Graph, measured_at_monotonic_ns: u64) -> Self {
        let second_end_ns = the_end_of_the_second_last_ended_by(measured_at_monotonic_ns);
        let mut nodes = Self::default();
        for node in graph
            .traversal()
            .v(())
            .iter()
            .filter(|node| !is_a_node_type_the_runtime_runs_for_itself(&node.node_type))
        {
            let metrics = node.get::<NodeMetrics>();
            let how_it_runs = how_it_runs(graph, node, metrics);
            let runs = metrics
                .filter(|_| how_it_runs == HowAMeasuredNodeRunsOnTheWire::OnEachTickOrMessage)
                .map(|metrics| {
                    metrics
                        .runs_by_second()
                        .and_then(|runs| runs.in_the_second_that_ended_at(second_end_ns).copied())
                        .unwrap_or_default()
                });
            let graphics_time = metrics.and_then(|metrics| {
                metrics
                    .graphics_time
                    .in_the_second_that_ended_at(second_end_ns)
            });
            nodes.did.add_a_node(runs.as_ref(), graphics_time);
            let (name, comp) = the_name_and_comp_of(graph, node);
            nodes.listed.0.push(MeasuredNodeOnTheWire {
                node_id: node.node_uuid.to_string(),
                node: name,
                comp,
                runs: how_it_runs,
            });
        }
        nodes
    }
}

fn how_it_runs(
    graph: &Graph,
    node: &GraphNode,
    metrics: Option<&NodeMetrics>,
) -> HowAMeasuredNodeRunsOnTheWire {
    if runs_inside_the_read_of_each_node_it_feeds(graph, &node.id)
        || was_placed_fused_into_the_island_of_another(graph, &node.id)
    {
        return HowAMeasuredNodeRunsOnTheWire::InsideTheRunsOfOthers;
    }
    match metrics.and_then(|metrics| metrics.execution.as_ref()) {
        None => HowAMeasuredNodeRunsOnTheWire::NotStarted,
        Some(ProcessExecution::Manual) => HowAMeasuredNodeRunsOnTheWire::OnItsOwn,
        Some(_) => HowAMeasuredNodeRunsOnTheWire::OnEachTickOrMessage,
    }
}

/// Adds one node to the columns.
trait NodeAddedToItsColumns {
    fn add_a_node(
        &mut self,
        runs: Option<&RunsOfANodeInOneSecond>,
        graphics_time: Option<Duration>,
    );
}

impl NodeAddedToItsColumns for NodesOfOneSecondOnTheWire {
    /// Add a node that made `runs`, `None` for one with no runs of its own.
    fn add_a_node(
        &mut self,
        runs: Option<&RunsOfANodeInOneSecond>,
        graphics_time: Option<Duration>,
    ) {
        let finished = runs.filter(|runs| runs.runs > 0);
        let as_many_were_within = |percent| {
            finished.map(|runs| milliseconds(runs.nanoseconds_as_many_were_within(percent)))
        };
        self.runs.push(runs.map(|runs| runs.runs));
        self.median_ms.push(as_many_were_within(50));
        self.ninety_ninth_percentile_ms
            .push(as_many_were_within(99));
        self.longest_ms
            .push(finished.map(|runs| milliseconds(runs.longest_ns)));
        self.processor_ms.push(
            finished
                .and_then(RunsOfANodeInOneSecond::processor_time_ns)
                .map(milliseconds),
        );
        self.ticks_skipped.push(runs.map(|runs| runs.ticks_skipped));
        self.graphics_ms
            .push(graphics_time.map(|took| milliseconds(took.as_nanos() as u64)));
    }
}

/// `ns` in milliseconds, to a microsecond.
fn milliseconds(ns: u64) -> f64 {
    (ns as f64 / 1_000.0).round() / 1_000.0
}
