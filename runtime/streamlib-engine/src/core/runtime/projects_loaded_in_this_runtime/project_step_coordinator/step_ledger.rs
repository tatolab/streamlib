// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project's step ledger: what each node ran and each link carried, read off
//! the graph at one moment, and whether a step closes on it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::the_barriers_part_of_the_graph::{
    beat_inbound_link_ids_told_to_a_node, step_progress_of_a_node,
};
use crate::core::graph::display_view_of_a_viewer::{
    is_a_link_of_a_display_view_of_a_viewer, is_the_display_view_of_a_viewer_type,
};
use crate::core::graph::{
    Graph, GraphEdgeWithComponents, GraphNodeWithComponents, GraphWeight,
    LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent, LinkState, LinkStateComponent,
    NodeMetrics, StateComponent, StepProgressReadingOfOneNode,
};
use crate::core::nodes::NodeState;

/// One node's entry on a project's step ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepLedgerEntryOfOneNode {
    pub(crate) display_name: String,
    pub(crate) step_progress: StepProgressReadingOfOneNode,
    pub(crate) has_failed: bool,
    /// Whether a new helper is being started in place of one that died, for
    /// a node not paced by real time.
    pub(crate) is_restarting_its_helper_inside_the_barrier: bool,
}

impl StepLedgerEntryOfOneNode {
    /// Whether the node will never finish a callback again.
    pub(super) fn has_ended(&self) -> bool {
        self.has_failed || self.step_progress.panicked_mid_callback
    }
}

/// One link's bag counts on a project's step ledger: what its producer wrote,
/// and what its destination took or lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct StepLedgerEntryOfOneLink {
    pub(crate) written_bags: u64,
    pub(crate) taken_bags: u64,
    pub(crate) dropped_bags: u64,
    /// Whether the link's destination is subscribed, so every bag written
    /// from here on reaches it.
    pub(crate) is_wired: bool,
    /// Whether a new helper of the link's destination is being started in
    /// place of one that died, so a bag written now may never reach it.
    pub(crate) destination_is_restarting_its_helper: bool,
}

impl StepLedgerEntryOfOneLink {
    /// Bags written and neither taken nor lost yet.
    pub(super) fn bags_in_flight(&self) -> u64 {
        self.written_bags
            .saturating_sub(self.taken_bags.saturating_add(self.dropped_bags))
    }
}

/// A project's step ledger as read at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct StepLedgerReading {
    pub(crate) nodes_by_node_run_id: BTreeMap<String, StepLedgerEntryOfOneNode>,
    pub(crate) links_by_link_id: BTreeMap<String, StepLedgerEntryOfOneLink>,
    /// Links in the graph left off the balance on this reading.
    pub(crate) link_ids_off_the_balance: BTreeSet<String>,
}

impl StepLedgerReading {
    /// Read the ledger off `graph`: each node's step progress and state, and
    /// each link's producer's written count beside its destination's taken and
    /// dropped counts.
    ///
    /// A link into a node that runs in each step, a continuous node or a
    /// reactive node following them, is left off. A continuous node takes what
    /// waits for it when it next runs, never within the step that wrote it. A
    /// follower takes what reached it only once the step's wave opens to its
    /// depth, and that wave opens only once the earlier waves' links settle, so
    /// a link into it on the balance would hold its own wave closed. So is a
    /// link into a windowed port, which takes its bags only
    /// once they fill a window, however many steps that spans, unless the
    /// port's node, on its host or in its helper process, was told and took the
    /// link as one of its beat inbound links and has not yet noted that it
    /// follows the steps: until it does, the link holds
    /// the step as any link into a reactive node does, so a window that fills
    /// in a step is taken in that step. So is a link to
    /// or from a node paced by real time, which stands outside the barrier.
    /// A link into a function node evaluated in its readers' islands is
    /// balanced once for each reader's read of its channel, under that read's
    /// identity, since the function node takes nothing itself.
    /// A viewer's display view is the viewer's, never the project's, so no step
    /// waits on it or on its link.
    pub(crate) fn read_off(graph: &Graph) -> Self {
        let mut reading = Self::default();
        let mut node_run_ids_that_take_bags_on_their_own_pace = std::collections::HashSet::new();
        let mut written_bags_by_output_port: HashMap<(String, String), u64> = HashMap::new();
        let mut taken_and_dropped_bags_by_link_id: HashMap<String, (u64, u64)> = HashMap::new();
        let mut link_ids_into_a_windowed_port = std::collections::HashSet::new();
        let mut beat_inbound_link_ids_of_nodes_not_following_the_steps_yet =
            std::collections::HashSet::new();
        let mut node_run_ids_paced_by_real_time = std::collections::HashSet::new();
        let mut node_run_ids_restarting_their_helper = std::collections::HashSet::new();
        for node in graph.traversal().v(()).iter() {
            if is_the_display_view_of_a_viewer_type(&node.node_type) {
                continue;
            }
            let metrics = node.get::<NodeMetrics>();
            let node_state = node.get::<StateComponent>().map(StateComponent::current);
            if node_state == Some(NodeState::Restarting) {
                node_run_ids_restarting_their_helper.insert(node.id().to_string());
            }
            let step_progress = step_progress_of_a_node(node);
            if step_progress.stands_outside_the_step_barrier {
                node_run_ids_paced_by_real_time.insert(node.id().to_string());
            }
            if step_progress.finishes_every_step {
                node_run_ids_that_take_bags_on_their_own_pace.insert(node.id().to_string());
            } else if !step_progress.stands_outside_the_step_barrier
                && let Some(told_beat_inbound_link_ids) = beat_inbound_link_ids_told_to_a_node(node)
            {
                beat_inbound_link_ids_of_nodes_not_following_the_steps_yet
                    .extend(told_beat_inbound_link_ids.iter().cloned());
            }
            reading.nodes_by_node_run_id.insert(
                node.id().to_string(),
                StepLedgerEntryOfOneNode {
                    display_name: node.display_name.clone(),
                    step_progress,
                    has_failed: node_state == Some(NodeState::Error),
                    is_restarting_its_helper_inside_the_barrier: node_state
                        == Some(NodeState::Restarting)
                        && !step_progress.stands_outside_the_step_barrier,
                },
            );
            let Some(metrics) = metrics else {
                continue;
            };
            let loss_counts = metrics.loss_counts.loss_count_snapshot();
            for (output_port, written_bags) in loss_counts.written_bags_by_output_port {
                written_bags_by_output_port
                    .insert((node.id().to_string(), output_port), written_bags);
            }
            for (link_id, taken_bags) in loss_counts.taken_bags_by_inbound_link {
                taken_and_dropped_bags_by_link_id
                    .entry(link_id)
                    .or_default()
                    .0 = taken_bags;
            }
            link_ids_into_a_windowed_port
                .extend(loss_counts.discarded_samples_by_inbound_link.into_keys());
            for (link_id, dropped_bags) in loss_counts.dropped_bags_by_inbound_link {
                taken_and_dropped_bags_by_link_id
                    .entry(link_id)
                    .or_default()
                    .1 = dropped_bags;
            }
        }
        for link in graph.traversal().e(()).iter() {
            if is_a_link_of_a_display_view_of_a_viewer(graph, link) {
                reading.link_ids_off_the_balance.insert(link.id.to_string());
                continue;
            }
            let is_wired = link
                .get::<LinkStateComponent>()
                .map_or(link.state, |link_state| link_state.0)
                == LinkState::Wired;
            let source_node_run_id = link.source().node_run_id().as_str();
            let written_bags = written_bags_by_output_port
                .get(&(
                    source_node_run_id.to_string(),
                    link.source().port_name().to_string(),
                ))
                .copied()
                .unwrap_or_default();
            // Each read is counted under its wiring link id.
            let wiring_link_ids_with_their_reader = link
                .get::<LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent>()
                .map(|read_through| {
                    read_through
                        .reads_by_island_link
                        .iter()
                        .map(|read| {
                            (
                                read.wiring_link_id.to_string(),
                                read.reader_input_port.node_run_id().as_str(),
                            )
                        })
                        .collect::<Vec<_>>()
                });
            if wiring_link_ids_with_their_reader.is_some() {
                reading.link_ids_off_the_balance.insert(link.id.to_string());
            }
            let balanced_links = wiring_link_ids_with_their_reader.unwrap_or_else(|| {
                vec![(link.id.to_string(), link.to_port().node_run_id().as_str())]
            });
            for (balanced_link_id, destination_node_run_id) in balanced_links {
                let into_a_windowed_port_that_takes_its_bags_on_its_own_pace =
                    link_ids_into_a_windowed_port.contains(balanced_link_id.as_str())
                        && !beat_inbound_link_ids_of_nodes_not_following_the_steps_yet
                            .contains(balanced_link_id.as_str());
                if node_run_ids_that_take_bags_on_their_own_pace.contains(destination_node_run_id)
                    || into_a_windowed_port_that_takes_its_bags_on_its_own_pace
                    || node_run_ids_paced_by_real_time.contains(source_node_run_id)
                    || node_run_ids_paced_by_real_time.contains(destination_node_run_id)
                {
                    reading.link_ids_off_the_balance.insert(balanced_link_id);
                    continue;
                }
                let (taken_bags, dropped_bags) = taken_and_dropped_bags_by_link_id
                    .get(balanced_link_id.as_str())
                    .copied()
                    .unwrap_or_default();
                reading.links_by_link_id.insert(
                    balanced_link_id,
                    StepLedgerEntryOfOneLink {
                        written_bags,
                        taken_bags,
                        dropped_bags,
                        is_wired,
                        destination_is_restarting_its_helper: node_run_ids_restarting_their_helper
                            .contains(destination_node_run_id),
                    },
                );
            }
        }
        reading
    }

    /// The display name of a node that failed or panicked, when one has.
    pub(crate) fn a_failed_node(&self) -> Option<&str> {
        self.nodes_by_node_run_id
            .values()
            .find(|node| node.has_ended())
            .map(|node| node.display_name.as_str())
    }

    /// Whether the node `node_run_id` will run no more in step `step_index`:
    /// it finished it, ended, is restarting its helper, or is no longer on
    /// the ledger.
    pub(crate) fn has_finished_the_step(&self, node_run_id: &str, step_index: u64) -> bool {
        self.nodes_by_node_run_id
            .get(node_run_id)
            .is_none_or(|node| {
                node.has_ended()
                    || node.is_restarting_its_helper_inside_the_barrier
                    || node.step_progress.lets_the_step_close(step_index)
            })
    }

    /// Whether step `step_index` closes on this reading: no node inside the
    /// barrier restarting its helper, every node idle, every node that
    /// finishes every step finished it, and every link carries no bag beyond the ones `in_flight_before_the_ledger_saw_it` holds.
    pub(crate) fn lets_the_step_close(
        &self,
        step_index: u64,
        in_flight_before_the_ledger_saw_it: &StepLedgerLinkBaselines,
    ) -> bool {
        self.nodes_by_node_run_id.values().all(|node| {
            !node.is_restarting_its_helper_inside_the_barrier
                && node.step_progress.lets_the_step_close(step_index)
        }) && self.links_by_link_id.iter().all(|(link_id, link)| {
            link.bags_in_flight()
                <= in_flight_before_the_ledger_saw_it.bags_in_flight_when_first_seen(link_id)
        })
    }
}

/// The bags each link held in flight when its destination subscribed: a link
/// wired mid-run joins with whatever its producer wrote before it, and a link
/// whose destination's helper was restarted with whatever the dead helper
/// left unread, neither of which will ever reach it. A baseline only falls
/// after that, to what the link holds in flight once its destination takes a
/// bag the baseline counted as never reaching it.
#[derive(Debug, Default)]
pub(crate) struct StepLedgerLinkBaselines {
    bags_in_flight_by_link_id: HashMap<String, u64>,
}

impl StepLedgerLinkBaselines {
    /// Follow the links of `reading`: a link not wired yet, or whose
    /// destination is restarting its helper, is baselined at what it holds in
    /// flight now; a wired one keeps the baseline it had when it was first seen
    /// so, also while it is off the balance, lowered to what it holds in
    /// flight whenever that is less; and a link gone from the graph is
    /// forgotten.
    pub(crate) fn follow_the_links_in(&mut self, reading: &StepLedgerReading) {
        self.bags_in_flight_by_link_id.retain(|link_id, _| {
            reading.links_by_link_id.contains_key(link_id)
                || reading.link_ids_off_the_balance.contains(link_id)
        });
        for (link_id, link) in &reading.links_by_link_id {
            if link.is_wired && !link.destination_is_restarting_its_helper {
                let baseline = self
                    .bags_in_flight_by_link_id
                    .entry(link_id.clone())
                    .or_insert_with(|| link.bags_in_flight());
                *baseline = (*baseline).min(link.bags_in_flight());
            } else {
                self.bags_in_flight_by_link_id
                    .insert(link_id.clone(), link.bags_in_flight());
            }
        }
    }

    pub(super) fn bags_in_flight_when_first_seen(&self, link_id: &str) -> u64 {
        self.bags_in_flight_by_link_id
            .get(link_id)
            .copied()
            .unwrap_or_default()
    }
}
