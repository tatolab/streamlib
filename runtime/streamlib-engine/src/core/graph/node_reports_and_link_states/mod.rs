// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What changes in a running graph with no graph event telling of it: what each node reports of
//! itself, and whether each link is wired.

use std::collections::HashMap;
use std::sync::Arc;

use streamlib_ipc_types::BlocksAndValuesOfOneNameBoardEntry;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticOnTheWire, NodeBackgroundWorkOnTheWire, NodeHealthOnTheWire,
};

use super::{
    Graph, GraphNode, GraphNodeWithComponents, LinkUniqueId, NodeContents, NodeMetrics, NodeRunId,
    StateComponent,
};
use crate::core::descriptors::PortStreamFacts;
use crate::core::json_schema::{LinkStateOutput, the_state_of_a_link_and_why};

/// What every node of a graph reports of itself and the state of every link, as they stood once.
/// Its counts and times are left out: they change all the time, and live performance tells them.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct NodeReportsAndLinkStates {
    nodes: HashMap<NodeRunId, WhatANodeReports>,
    links: HashMap<LinkUniqueId, (LinkStateOutput, Option<String>)>,
}

#[derive(Debug, PartialEq)]
struct WhatANodeReports {
    health: (NodeHealthOnTheWire, Vec<DiagnosticOnTheWire>),
    contents: WhatANodeHolds,
    background_work: Vec<NodeBackgroundWorkOnTheWire>,
    /// Of each output port, in order.
    stream_facts: Vec<Option<PortStreamFacts>>,
    /// The name of each step it timed, whose times a client may read once it knows of them.
    steps_timed: Vec<String>,
}

/// What a node holds inside it, as it last reported. Two looks between which it reported nothing
/// share one list, which are told alike without reading each row of a big scene.
#[derive(Debug)]
struct WhatANodeHolds(Option<NodeContents>);

impl PartialEq for WhatANodeHolds {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(this), Some(other)) => Arc::ptr_eq(this, other) || this == other,
            (this, other) => this.is_none() && other.is_none(),
        }
    }
}

impl NodeReportsAndLinkStates {
    /// Read them off `graph`.
    pub(crate) fn read_off(graph: &Graph) -> Self {
        Self {
            nodes: graph
                .traversal()
                .v(())
                .iter()
                .filter_map(|node| Some((node.id.clone(), what_a_node_reports(node)?)))
                .collect(),
            links: graph
                .traversal()
                .e(())
                .iter()
                .map(|link| (link.id.clone(), the_state_of_a_link_and_why(link)))
                .collect(),
        }
    }
}

fn what_a_node_reports(node: &GraphNode) -> Option<WhatANodeReports> {
    let state = node.get::<StateComponent>()?.clone_inner();
    let (_, background_work) = state.state_and_background_work_of_the_node();
    Some(WhatANodeReports {
        health: state.the_health_of_the_node(&node.diagnostic_place()),
        contents: WhatANodeHolds(state.contents_of_the_node().map(|held| held.rows)),
        background_work,
        stream_facts: node
            .ports
            .outputs
            .iter()
            .map(|port| {
                node.stream_facts_of_output_ports()
                    .current_facts_of(&port.name)
            })
            .collect(),
        steps_timed: node
            .get::<NodeMetrics>()
            .into_iter()
            .flat_map(NodeMetrics::blocks_and_values_of_each_name)
            .filter(BlocksAndValuesOfOneNameBoardEntry::a_block_finished)
            .filter_map(|step| step.name_written())
            .collect(),
    })
}

#[cfg(test)]
mod tests;
