// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What became of the messages sent on each link of a graph, read off both its ends at once.

use std::collections::{BTreeMap, HashMap};

use streamlib_runtime_client_contract::local_api_wire_contract::GraphLinkMessagesOnTheWire;

use super::{
    Graph, GraphNodeWithComponents, Link, LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent,
    NodeMetrics,
};
use crate::core::graph::GraphEdgeWithComponents;
use crate::core::media_clock::MediaClock;
use crate::iceoryx2::{MessagesOfALinkAtItsReaders, NumberingOfAnOutputPort, messages_of_a_link};

/// What each node of a graph counted of its links' messages at one moment.
pub(crate) struct MessagesOfEachLinkOfAGraph {
    at_their_readers_by_link_id: BTreeMap<String, MessagesOfALinkAtItsReaders>,
    /// By the source node's run id, then its output port.
    numbered_by_their_sources: HashMap<String, BTreeMap<String, NumberingOfAnOutputPort>>,
    read_at_monotonic_ns: u64,
}

impl MessagesOfEachLinkOfAGraph {
    pub(crate) fn read_off(graph: &Graph) -> Self {
        let mut at_their_readers_by_link_id = BTreeMap::new();
        let mut numbered_by_their_sources = HashMap::new();
        for node in graph.traversal().v(()).iter() {
            let Some(metrics) = node.get::<NodeMetrics>() else {
                continue;
            };
            let counted = metrics.loss_counts.loss_count_snapshot();
            at_their_readers_by_link_id.extend(counted.messages_by_inbound_link);
            numbered_by_their_sources.insert(node.id.to_string(), counted.numbering_by_output_port);
        }
        Self {
            at_their_readers_by_link_id,
            numbered_by_their_sources,
            read_at_monotonic_ns: MediaClock::now().as_nanos() as u64,
        }
    }

    /// What became of the messages sent on `link`, each of its readers' added up where several
    /// evaluate the function node it feeds; `None` where no node reads it from a channel.
    pub(crate) fn of(&self, link: &Link) -> Option<GraphLinkMessagesOnTheWire> {
        let numbered_by_its_source = self
            .numbered_by_their_sources
            .get(link.source().node_run_id().as_str())
            .and_then(|ports| ports.get(link.source().port_name()));
        let link_ids_it_is_read_under = link
            .get::<LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent>()
            .map_or_else(
                || vec![link.id.as_str()],
                |read_through| {
                    read_through
                        .reads_by_island_link
                        .iter()
                        .map(|read| read.wiring_link_id.as_str())
                        .collect()
                },
            );
        link_ids_it_is_read_under
            .into_iter()
            .filter_map(|link_id| self.at_their_readers_by_link_id.get(link_id))
            .map(|at_its_readers| {
                messages_of_a_link(
                    at_its_readers,
                    numbered_by_its_source,
                    self.read_at_monotonic_ns,
                )
            })
            .reduce(|one, other| GraphLinkMessagesOnTheWire {
                sent: one.sent + other.sent,
                read: one.read + other.read,
                passed_over: one.passed_over + other.passed_over,
                dropped: one.dropped + other.dropped,
                waiting: one.waiting + other.waiting,
                first_drop_noticed_ms_ago: one
                    .first_drop_noticed_ms_ago
                    .max(other.first_drop_noticed_ms_ago),
            })
    }
}
