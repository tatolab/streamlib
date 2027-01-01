// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What an open project did in each of the last seconds, measured once for every client watching
//! it.

mod lists_seconds_name;
mod nodes_of_one_second;
mod past_hour;
mod runs_of_a_node_counted_by_second;
mod steps_and_values_of_one_second;
mod wires_of_one_second;

pub(crate) use nodes_of_one_second::NodesOfOneSecond;
pub(crate) use past_hour::{MomentOfAMeasurement, PastHourOfOneProject};
pub(crate) use runs_of_a_node_counted_by_second::RunsOfANodeCountedBySecond;
pub(crate) use steps_and_values_of_one_second::StepsAndValuesOfOneSecond;
pub(crate) use wires_of_one_second::WiresOfOneSecond;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    LivePerformanceMeasuredOnTheWire, LivePerformanceOfOneSecondOnTheWire, MeasuredNodesOnTheWire,
    MeasuredStepsAndValuesOnTheWire, MeasuredWiresOnTheWire,
};

use lists_seconds_name::ListsSecondsName;

use crate::core::context::ProjectClock;
use crate::core::graph::display_view_of_a_viewer::is_a_node_type_the_runtime_runs_for_itself;
use crate::core::graph::{Graph, GraphNode};
use crate::core::media_clock::MediaClock;
use crate::core::runtime::LoadedProjectTag;

const SECONDS_KEPT: usize = 60;

pub(crate) const NANOSECONDS_IN_A_SECOND: u64 = 1_000_000_000;

/// The end of the whole second of the machine's monotonic clock last ended by `monotonic_ns`.
pub(crate) fn the_end_of_the_second_last_ended_by(monotonic_ns: u64) -> u64 {
    monotonic_ns - monotonic_ns % NANOSECONDS_IN_A_SECOND
}

/// How long until the machine's monotonic clock ends the whole second it is in.
pub(crate) fn until_the_second_ends() -> Duration {
    let now_ns = MediaClock::now().as_nanos() as u64;
    Duration::from_nanos(NANOSECONDS_IN_A_SECOND - now_ns % NANOSECONDS_IN_A_SECOND)
}

/// The nodes of `graph`, without those the runtime runs for itself.
fn measured_nodes_of(graph: &Graph) -> impl Iterator<Item = &GraphNode> {
    graph
        .traversal()
        .v(())
        .iter()
        .filter(|node| !is_a_node_type_the_runtime_runs_for_itself(&node.node_type))
}

/// `ns` in milliseconds, to a microsecond.
pub(crate) fn milliseconds(ns: u64) -> f64 {
    (ns as f64 / 1_000.0).round() / 1_000.0
}

/// The name of `node` of `graph` in the comp it runs in, and that comp; its whole name for a node of
/// none.
fn the_name_and_comp_of(graph: &Graph, node: &GraphNode) -> (String, Option<String>) {
    match graph.the_comp_a_node_runs_in(node) {
        Some(running) => (running.own_name, Some(running.comp)),
        None => (node.display_name.clone(), None),
    }
}

/// What one measurement read off a running project.
#[derive(Debug, Default)]
pub(crate) struct MeasuredOfOneSecond {
    pub(crate) wires: WiresOfOneSecond,
    pub(crate) nodes: NodesOfOneSecond,
    pub(crate) steps_and_values: StepsAndValuesOfOneSecond,
    /// The ticks the project has skipped so far for its graphics frames under way.
    pub(crate) ticks_skipped_for_the_graphics_card_so_far: u64,
}

/// The last second and the last of each kind of list a viewer was sent, of the project as it was
/// loaded then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LivePerformanceLastSent {
    project_tag: LoadedProjectTag,
    second: u64,
    wire_list: u64,
    node_list: u64,
    step_and_value_list: u64,
}

/// What a loaded project did in each of its last seconds.
#[derive(Default)]
pub(crate) struct LivePerformanceOfOneProject {
    measured: Mutex<MeasuredSoFar>,
    /// How far its project time ran behind its pace as the last second was measured, which a hold
    /// that ended since moved.
    project_ns_behind_the_pace: Mutex<Option<i64>>,
}

#[derive(Default)]
struct MeasuredSoFar {
    /// How many seconds were measured; the last of `seconds` is numbered this.
    seconds_measured: u64,
    seconds: VecDeque<Arc<LivePerformanceOfOneSecondOnTheWire>>,
    wire_lists: ListsSecondsName<MeasuredWiresOnTheWire>,
    node_lists: ListsSecondsName<MeasuredNodesOnTheWire>,
    step_and_value_lists: ListsSecondsName<MeasuredStepsAndValuesOnTheWire>,
    ticks_skipped_for_the_graphics_card_so_far: u64,
}

impl LivePerformanceOfOneProject {
    /// `project_clock`, where the content read in the second that just ended aged on it: `None`
    /// where it steps, runs at another speed than the machine's clock, or was held in that second.
    pub(crate) fn clock_content_aged_on<'clock>(
        &self,
        project_clock: &'clock ProjectClock,
    ) -> Option<&'clock ProjectClock> {
        let behind = project_clock.published().project_ns_behind_the_pace;
        let was_behind = self.project_ns_behind_the_pace.lock().replace(behind);
        (project_clock.spec_is_real()
            && !project_clock.is_held()
            && was_behind.is_none_or(|was_behind| was_behind == behind))
        .then_some(project_clock)
    }

    /// Keep a second measured at `measured_at_monotonic_ns`, letting go of the oldest past a
    /// minute.
    pub(crate) fn keep(&self, measured_at_monotonic_ns: u64, second: MeasuredOfOneSecond) {
        let MeasuredOfOneSecond {
            wires:
                WiresOfOneSecond {
                    listed: wires_listed,
                    counts: mut wires,
                },
            nodes:
                NodesOfOneSecond {
                    listed: nodes_listed,
                    did: mut nodes,
                    ..
                },
            steps_and_values:
                StepsAndValuesOfOneSecond {
                    listed: steps_and_values_listed,
                    came_to: mut steps_and_values,
                },
            ticks_skipped_for_the_graphics_card_so_far,
        } = second;
        let mut measured = self.measured.lock();
        wires.wire_list = measured.wire_lists.number_of(wires_listed);
        nodes.node_list = measured.node_lists.number_of(nodes_listed);
        steps_and_values.step_and_value_list = measured
            .step_and_value_lists
            .number_of(steps_and_values_listed);
        let skipped_before = std::mem::replace(
            &mut measured.ticks_skipped_for_the_graphics_card_so_far,
            ticks_skipped_for_the_graphics_card_so_far,
        );
        measured
            .seconds
            .push_back(Arc::new(LivePerformanceOfOneSecondOnTheWire {
                measured_at_us: measured_at_monotonic_ns / 1_000,
                wires,
                nodes,
                steps_and_values,
                ticks_skipped_for_the_graphics_card: ticks_skipped_for_the_graphics_card_so_far
                    .saturating_sub(skipped_before),
            }));
        measured.seconds_measured += 1;
        while measured.seconds.len() > SECONDS_KEPT {
            measured.seconds.pop_front();
        }
        if let Some(the_oldest) = measured.seconds.front().map(Arc::clone) {
            measured
                .wire_lists
                .let_go_of_those_before(the_oldest.wires.wire_list);
            measured
                .node_lists
                .let_go_of_those_before(the_oldest.nodes.node_list);
            measured
                .step_and_value_lists
                .let_go_of_those_before(the_oldest.steps_and_values.step_and_value_list);
        }
    }

    /// Every second kept that a viewer last sent `last_sent` was not sent, of the project
    /// `project_id` loaded as `project_tag`, beside what it is then last sent; `None` where there
    /// is none.
    pub(crate) fn measured_since(
        &self,
        last_sent: Option<LivePerformanceLastSent>,
        project_id: &str,
        project_tag: LoadedProjectTag,
    ) -> Option<(LivePerformanceMeasuredOnTheWire, LivePerformanceLastSent)> {
        let last_sent = last_sent.filter(|last_sent| last_sent.project_tag == project_tag);
        let (seconds, wire_lists, node_lists, step_and_value_lists, now_last_sent) = {
            let measured = self.measured.lock();
            let not_sent = measured
                .seconds_measured
                .saturating_sub(last_sent.map_or(0, |last_sent| last_sent.second))
                .min(measured.seconds.len() as u64) as usize;
            let seconds: Vec<_> = measured
                .seconds
                .range(measured.seconds.len() - not_sent..)
                .cloned()
                .collect();
            let the_oldest = seconds.first()?;
            let wire_lists = measured.wire_lists.not_sent_since(
                last_sent.map_or(0, |last_sent| last_sent.wire_list),
                the_oldest.wires.wire_list,
            );
            let node_lists = measured.node_lists.not_sent_since(
                last_sent.map_or(0, |last_sent| last_sent.node_list),
                the_oldest.nodes.node_list,
            );
            let step_and_value_lists = measured.step_and_value_lists.not_sent_since(
                last_sent.map_or(0, |last_sent| last_sent.step_and_value_list),
                the_oldest.steps_and_values.step_and_value_list,
            );
            let now_last_sent = LivePerformanceLastSent {
                project_tag,
                second: measured.seconds_measured,
                wire_list: measured.wire_lists.the_last_number(),
                node_list: measured.node_lists.the_last_number(),
                step_and_value_list: measured.step_and_value_lists.the_last_number(),
            };
            (
                seconds,
                wire_lists,
                node_lists,
                step_and_value_lists,
                now_last_sent,
            )
        };
        Some((
            LivePerformanceMeasuredOnTheWire {
                project_id: project_id.to_owned(),
                starts_over: last_sent.is_none(),
                wire_lists: wire_lists.into_iter().map(Arc::unwrap_or_clone).collect(),
                node_lists: node_lists.into_iter().map(Arc::unwrap_or_clone).collect(),
                step_and_value_lists: step_and_value_lists
                    .into_iter()
                    .map(Arc::unwrap_or_clone)
                    .collect(),
                seconds: seconds.into_iter().map(Arc::unwrap_or_clone).collect(),
            },
            now_last_sent,
        ))
    }
}

#[cfg(test)]
mod tests;
