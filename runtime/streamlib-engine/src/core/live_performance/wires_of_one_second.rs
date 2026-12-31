// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wires between a graph's running nodes and what became of their messages, read off once.

use std::collections::HashMap;

use streamlib_ipc_types::{ContentReadAtOneMoment, ContentReadOnOneLink};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    EndOfAMeasuredWireOnTheWire, MeasuredWireOnTheWire, MeasuredWiresOnTheWire,
    WireCountsOfOneSecondOnTheWire,
};

use super::lists_seconds_name::WhatASecondLists;
use super::{the_end_of_the_second_last_ended_by, the_name_and_comp_of};
use crate::core::compiler::compiler_ops::function_node_island::runs_inside_the_read_of_each_node_it_feeds;
use crate::core::context::ProjectClock;
use crate::core::graph::{
    Graph, GraphNode, LinkAsGiven, MessagesOfEachLinkOfAGraph,
    the_pin_a_link_out_of_an_output_carries,
};

/// The wires of a graph.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WiresListed {
    pub(super) counted: Vec<MeasuredWireOnTheWire>,
    pub(super) worked_out_at_each_read: Vec<MeasuredWireOnTheWire>,
}

impl WhatASecondLists for WiresListed {
    type List = MeasuredWiresOnTheWire;

    fn lists_the_same_as(&self, list: &MeasuredWiresOnTheWire) -> bool {
        self.counted == list.counted && self.worked_out_at_each_read == list.worked_out_at_each_read
    }

    fn numbered(self, wire_list: u64) -> MeasuredWiresOnTheWire {
        MeasuredWiresOnTheWire {
            wire_list,
            counted: self.counted,
            worked_out_at_each_read: self.worked_out_at_each_read,
        }
    }
}

/// The wires of a graph and the counts of each at the end of one second.
#[derive(Debug, Default)]
pub(crate) struct WiresOfOneSecond {
    pub(super) listed: WiresListed,
    pub(super) counts: WireCountsOfOneSecondOnTheWire,
}

impl WiresOfOneSecond {
    /// Read off `graph`'s wires as they stand at `measured_at_monotonic_ns`, with the age on
    /// `clock_content_ages_on` of the content read on each in the second that ended last; no age
    /// where none does.
    pub(crate) fn read_off(
        graph: &Graph,
        measured_at_monotonic_ns: u64,
        clock_content_ages_on: Option<&ProjectClock>,
    ) -> Self {
        let nodes: HashMap<_, _> = graph
            .traversal()
            .v(())
            .iter()
            .map(|node| (&node.id, node))
            .collect();
        let end_at = |node: &GraphNode, port: &str| {
            let (node_name, comp) = the_name_and_comp_of(graph, node);
            EndOfAMeasuredWireOnTheWire {
                node_id: node.node_uuid.to_string(),
                node: node_name,
                comp,
                port: port.to_owned(),
            }
        };
        let messages_of_each_link = MessagesOfEachLinkOfAGraph::read_off(graph);
        let mut listed = WiresListed::default();
        let mut counts = WireCountsOfOneSecondOnTheWire::default();
        let mut ages_of_the_last_read = Vec::new();
        let mut ages_of_the_oldest_read = Vec::new();
        for link in LinkAsGiven::every_one_of(graph) {
            let (source, target) = (link.source(), link.target());
            let (Some(source_node), Some(target_node)) = (
                nodes.get(source.node_run_id()),
                nodes.get(target.node_run_id()),
            ) else {
                continue;
            };
            let link_into_its_reader = link.link_into_its_reader();
            let wire = MeasuredWireOnTheWire {
                link: link.link_id().to_string(),
                made: messages_of_each_link.number_of_the_readers_now_of(link_into_its_reader),
                carries: the_pin_a_link_out_of_an_output_carries(
                    graph,
                    source.node_run_id(),
                    source.port_name(),
                )
                .map(|pin| pin.pin_type),
                source: end_at(source_node, source.port_name()),
                target: end_at(target_node, target.port_name()),
            };
            let Some(messages) = messages_of_each_link.of(link_into_its_reader) else {
                if runs_inside_the_read_of_each_node_it_feeds(graph, source.node_run_id()) {
                    listed.worked_out_at_each_read.push(wire);
                }
                continue;
            };
            listed.counted.push(wire);
            counts.sent.push(messages.sent);
            counts.read.push(messages.read);
            counts.passed_over.push(messages.passed_over);
            counts.dropped.push(messages.dropped);
            if let Some(project_clock) = clock_content_ages_on {
                let (last, oldest) = ages_when_read_ms(
                    messages_of_each_link.content_read_on(link_into_its_reader),
                    the_end_of_the_second_last_ended_by(measured_at_monotonic_ns),
                    project_clock,
                );
                ages_of_the_last_read.push(last);
                ages_of_the_oldest_read.push(oldest);
            }
        }
        if clock_content_ages_on.is_some() {
            counts.age_of_the_last_read_ms = Some(ages_of_the_last_read);
            counts.age_of_the_oldest_read_ms = Some(ages_of_the_oldest_read);
        }
        Self { listed, counts }
    }
}

/// How old the content read last, and the oldest read, in the second that ended at
/// `second_end_monotonic_ns` were as each was read, of what every reader of one wire read; `None`
/// where nothing was read in it.
pub(super) fn ages_when_read_ms<'read>(
    read_by_each_reader: impl Iterator<Item = &'read ContentReadOnOneLink>,
    second_end_monotonic_ns: u64,
    project_clock: &ProjectClock,
) -> (Option<f64>, Option<f64>) {
    let read_in_the_second: Vec<_> = read_by_each_reader
        .filter_map(|read| read.in_the_second_that_ended_at(second_end_monotonic_ns))
        .collect();
    let last = read_in_the_second
        .iter()
        .map(|read| read.last)
        .max_by_key(|last| last.read_at_monotonic_ns)
        .map(|last| age_when_read_ms(last, project_clock));
    let oldest = read_in_the_second
        .iter()
        .map(|read| age_when_read_ms(read.oldest, project_clock))
        .max_by(f64::total_cmp);
    (last, oldest)
}

/// How old `read` was as it was read, in milliseconds of `project_clock`'s time to a tenth; zero
/// for content stamped with a time still to come.
fn age_when_read_ms(read: ContentReadAtOneMoment, project_clock: &ProjectClock) -> f64 {
    let read_at_ns = project_clock.project_time_ns_at(read.read_at_monotonic_ns as i64);
    let age_ns = read_at_ns.saturating_sub(read.content_time_ns).max(0);
    (age_ns as f64 / 100_000.0).round() / 10.0
}
