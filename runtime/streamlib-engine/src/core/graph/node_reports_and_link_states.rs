// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What changes in a running graph with no graph event telling of it: what each node reports of
//! itself, and whether each link is wired.

use std::collections::HashMap;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticOnTheWire, NodeBackgroundWorkOnTheWire, NodeHealthOnTheWire,
};

use super::{
    Graph, GraphNode, GraphNodeWithComponents, LinkUniqueId, NodeContents, NodeRunId,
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
    process_raising_because: Option<String>,
    not_ready_because: Option<String>,
    contents: Option<NodeContents>,
    background_work: Vec<NodeBackgroundWorkOnTheWire>,
    health: (NodeHealthOnTheWire, Vec<DiagnosticOnTheWire>),
    /// Of each output port, in order.
    stream_facts: Vec<Option<PortStreamFacts>>,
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
        process_raising_because: state.why_process_is_raising(),
        not_ready_because: state.why_the_node_is_not_ready(),
        contents: state.contents_of_the_node(),
        background_work,
        health: node.health_and_diagnostics()?,
        stream_facts: node
            .ports
            .outputs
            .iter()
            .map(|port| {
                node.stream_facts_of_output_ports()
                    .current_facts_of(&port.name)
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests;
