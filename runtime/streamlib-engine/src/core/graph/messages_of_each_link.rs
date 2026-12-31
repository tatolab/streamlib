// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each link of a graph as it was given, and what became of the messages sent on it, read off both
//! its ends at once.

use std::collections::{BTreeMap, HashMap, HashSet};

use streamlib_ipc_types::ContentReadOnOneLink;
use streamlib_runtime_client_contract::local_api_wire_contract::GraphLinkMessagesOnTheWire;

use super::display_view_of_a_viewer::is_a_link_of_a_display_view_of_a_viewer;
use super::{
    Graph, GraphNodeWithComponents, InputLinkPortRef, Link,
    LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent, LinkUniqueId, NodeMetrics,
    OutputLinkPortRef,
};
use crate::core::compiler::compiler_ops::function_node_pool::{
    LinkCarriedThroughTheFunctionNodePool, the_links_carried_through_the_function_node_pool_of,
};
use crate::core::graph::GraphEdgeWithComponents;
use crate::core::media_clock::MediaClock;
use crate::iceoryx2::{MessagesOfALinkAtItsReaders, NumberingOfAnOutputPort, messages_of_a_link};

/// One link as the graph was given it.
pub(crate) enum LinkAsGiven<'graph> {
    /// Wired as the one link it is.
    Itself(&'graph Link),
    /// Wired as two, into the function node pool and out of it.
    CarriedThroughTheFunctionNodePool(LinkCarriedThroughTheFunctionNodePool<'graph>),
}

impl<'graph> LinkAsGiven<'graph> {
    /// Every link of `graph`'s project, in the order the graph holds them, one carried through the
    /// function node pool where its link into the pool stands. A link of a viewer's display view is
    /// the viewer's and left out.
    pub(crate) fn every_one_of(graph: &'graph Graph) -> Vec<Self> {
        let mut carried_links = the_links_carried_through_the_function_node_pool_of(graph);
        let links_out_of_the_pool: HashSet<LinkUniqueId> = carried_links
            .iter()
            .map(|carried| carried.out_of_the_function_node_pool.id.clone())
            .collect();
        graph
            .traversal()
            .e(())
            .iter()
            .filter(|link| {
                !is_a_link_of_a_display_view_of_a_viewer(graph, link)
                    && !links_out_of_the_pool.contains(&link.id)
            })
            .map(|link| {
                carried_links
                    .iter()
                    .position(|carried| carried.into_the_function_node_pool.id == link.id)
                    .map_or(Self::Itself(link), |carried| {
                        Self::CarriedThroughTheFunctionNodePool(carried_links.swap_remove(carried))
                    })
            })
            .collect()
    }

    pub(crate) fn link_id(&self) -> &LinkUniqueId {
        match self {
            Self::Itself(link) => &link.id,
            Self::CarriedThroughTheFunctionNodePool(carried) => &carried.carried_link_id,
        }
    }

    pub(crate) fn source(&self) -> &'graph OutputLinkPortRef {
        match self {
            Self::Itself(link) => link.source(),
            Self::CarriedThroughTheFunctionNodePool(carried) => {
                carried.into_the_function_node_pool.source()
            }
        }
    }

    pub(crate) fn target(&self) -> &'graph InputLinkPortRef {
        self.link_into_its_reader().to_port()
    }

    /// The link its reader reads, whose counts are its own.
    pub(crate) fn link_into_its_reader(&self) -> &'graph Link {
        match self {
            Self::Itself(link) => link,
            Self::CarriedThroughTheFunctionNodePool(carried) => {
                carried.out_of_the_function_node_pool
            }
        }
    }
}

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
        self.at_each_reader_of(link)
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

    /// What each reader of `link` read of its content.
    pub(crate) fn content_read_on<'read>(
        &'read self,
        link: &'read Link,
    ) -> impl Iterator<Item = &'read ContentReadOnOneLink> {
        self.at_each_reader_of(link)
            .map(|at_its_readers| &at_its_readers.at_its_reader_now.content_read)
    }

    /// A number of the readers `link` has now, another once the wire is made again; within what a
    /// JavaScript number holds exactly.
    pub(crate) fn number_of_the_readers_now_of(&self, link: &Link) -> u64 {
        const LARGEST_EXACT_IN_JAVASCRIPT: u64 = (1 << 53) - 1;
        self.at_each_reader_of(link)
            .map(|at_its_readers| at_its_readers.at_its_reader_now.subscriber)
            .fold(0, u64::wrapping_add)
            & LARGEST_EXACT_IN_JAVASCRIPT
    }

    /// What became of `link`'s messages under each id it is read under.
    fn at_each_reader_of<'read>(
        &'read self,
        link: &'read Link,
    ) -> impl Iterator<Item = &'read MessagesOfALinkAtItsReaders> {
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
    }
}
