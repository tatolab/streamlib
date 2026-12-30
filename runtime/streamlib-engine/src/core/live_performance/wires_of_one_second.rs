// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wires between a graph's running nodes and what became of their messages, read off once.

use std::collections::HashMap;

use streamlib_ipc_types::ContentReadAtOneMoment;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    EndOfAMeasuredWireOnTheWire, MeasuredWireOnTheWire, MeasuredWiresOnTheWire,
    WireCountsOfOneSecondOnTheWire,
};

use super::{NANOSECONDS_IN_A_SECOND, the_end_of_the_second_last_ended_by};
use crate::core::compiler::compiler_ops::function_node_island::runs_inside_the_read_of_each_node_it_feeds;
use crate::core::context::ProjectClock;
use crate::core::graph::{Graph, LinkAsGiven, MessagesOfEachLinkOfAGraph};

/// The wires of a graph.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WiresListed {
    pub(super) counted: Vec<MeasuredWireOnTheWire>,
    pub(super) worked_out_at_each_read: Vec<MeasuredWireOnTheWire>,
}

impl WiresListed {
    pub(super) fn lists_the_same_as(&self, list: &MeasuredWiresOnTheWire) -> bool {
        self.counted == list.counted && self.worked_out_at_each_read == list.worked_out_at_each_read
    }

    pub(super) fn numbered(self, wire_list: u64) -> MeasuredWiresOnTheWire {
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
        let end_of = {
            let nodes: HashMap<_, _> = graph
                .traversal()
                .v(())
                .iter()
                .map(|node| (node.id.clone(), node))
                .collect();
            move |node_id, port: &str| {
                let node = nodes.get(node_id)?;
                let (node_name, comp) = match graph.the_comp_a_node_runs_in(node) {
                    Some(running) => (running.own_name, Some(running.comp)),
                    None => (node.display_name.clone(), None),
                };
                Some(EndOfAMeasuredWireOnTheWire {
                    node_id: node.node_uuid.to_string(),
                    node: node_name,
                    comp,
                    port: port.to_owned(),
                })
            }
        };
        let messages_of_each_link = MessagesOfEachLinkOfAGraph::read_off(graph);
        let mut listed = WiresListed::default();
        let mut counts = WireCountsOfOneSecondOnTheWire::default();
        let mut ages_of_the_last_read = Vec::new();
        let mut ages_of_the_oldest_read = Vec::new();
        for link in LinkAsGiven::every_one_of(graph) {
            let (source, target) = (link.source(), link.target());
            let (Some(source_end), Some(target_end)) = (
                end_of(source.node_run_id(), source.port_name()),
                end_of(target.node_run_id(), target.port_name()),
            ) else {
                continue;
            };
            let link_into_its_reader = link.link_into_its_reader();
            let wire = MeasuredWireOnTheWire {
                link: link.link_id().to_string(),
                made_again: messages_of_each_link.readers_before_now_of(link_into_its_reader)
                    as u64,
                source: source_end,
                target: target_end,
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
                let second_end = the_end_of_the_second_last_ended_by(measured_at_monotonic_ns);
                let age_ms = |read: ContentReadAtOneMoment| age_when_read_ms(read, project_clock);
                let content_read = || messages_of_each_link.content_read_on(link_into_its_reader);
                ages_of_the_last_read.push(
                    content_read()
                        .map(|read| read.last)
                        .filter(|last| {
                            last.read_at_monotonic_ns
                                >= second_end.saturating_sub(NANOSECONDS_IN_A_SECOND)
                        })
                        .max_by_key(|last| last.read_at_monotonic_ns)
                        .map(age_ms),
                );
                ages_of_the_oldest_read.push(
                    content_read()
                        .filter_map(|read| read.oldest_in_the_second_that_ended_at(second_end))
                        .map(age_ms)
                        .max_by(f64::total_cmp),
                );
            }
        }
        if clock_content_ages_on.is_some() {
            counts.age_of_the_last_read_ms = Some(ages_of_the_last_read);
            counts.age_of_the_oldest_read_ms = Some(ages_of_the_oldest_read);
        }
        Self { listed, counts }
    }
}

/// How old `read` was as it was read, in milliseconds of `project_clock`'s time to a tenth; zero
/// for content stamped with a time still to come.
fn age_when_read_ms(read: ContentReadAtOneMoment, project_clock: &ProjectClock) -> f64 {
    let read_at_ns = project_clock.project_time_ns_at(read.read_at_monotonic_ns as i64);
    let age_ns = read_at_ns.saturating_sub(read.content_time_ns).max(0);
    (age_ns as f64 / 100_000.0).round() / 10.0
}
