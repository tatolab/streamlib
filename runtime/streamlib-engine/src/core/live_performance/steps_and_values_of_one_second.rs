// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The steps the nodes of a graph time, the values they report and the passes the graphics card runs
//! for them, and what they came to in one second, read off once.

use streamlib_ipc_types::BlocksAndValuesOfOneNameBoardEntry;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    MeasuredStepsAndValuesOnTheWire, NameANodeGaveOnTheWire, StepsAndValuesOfOneSecondOnTheWire,
};

use super::lists_seconds_name::WhatASecondLists;
use super::{measured_nodes_of, milliseconds, the_end_of_the_second_last_ended_by};
use crate::core::graph::{Graph, GraphNodeWithComponents, NodeMetrics};

/// The steps, values and graphics passes of the nodes of a graph.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct StepsAndValuesListed {
    pub(super) steps: Vec<NameANodeGaveOnTheWire>,
    pub(super) values: Vec<NameANodeGaveOnTheWire>,
    pub(super) graphics_passes: Vec<NameANodeGaveOnTheWire>,
}

impl WhatASecondLists for StepsAndValuesListed {
    type List = MeasuredStepsAndValuesOnTheWire;

    fn lists_the_same_as(&self, list: &MeasuredStepsAndValuesOnTheWire) -> bool {
        self.steps == list.steps
            && self.values == list.values
            && self.graphics_passes == list.graphics_passes
    }

    fn numbered(self, step_and_value_list: u64) -> MeasuredStepsAndValuesOnTheWire {
        MeasuredStepsAndValuesOnTheWire {
            step_and_value_list,
            steps: self.steps,
            values: self.values,
            graphics_passes: self.graphics_passes,
        }
    }
}

/// The steps, values and graphics passes of the nodes of a graph, and what they came to in one
/// second.
#[derive(Debug, Default)]
pub(crate) struct StepsAndValuesOfOneSecond {
    pub(super) listed: StepsAndValuesListed,
    pub(super) came_to: StepsAndValuesOfOneSecondOnTheWire,
}

impl StepsAndValuesOfOneSecond {
    /// Read off what those of `graph`'s nodes came to in the second that ended last at
    /// `measured_at_monotonic_ns`.
    pub(crate) fn read_off(graph: &Graph, measured_at_monotonic_ns: u64) -> Self {
        let second_end_ns = the_end_of_the_second_last_ended_by(measured_at_monotonic_ns);
        let mut steps_and_values = Self::default();
        for node in measured_nodes_of(graph) {
            let Some(metrics) = node.get::<NodeMetrics>() else {
                continue;
            };
            let node_id = node.node_uuid.to_string();
            for of_one_name in metrics.blocks_and_values_of_each_name() {
                steps_and_values.add_those_of_one_name(&node_id, &of_one_name, second_end_ns);
            }
            let graphics_time = metrics
                .graphics_time
                .graphics_time_at(measured_at_monotonic_ns);
            for (name, times) in graphics_time.into_iter().flat_map(|time| time.passes) {
                steps_and_values
                    .listed
                    .graphics_passes
                    .push(NameANodeGaveOnTheWire {
                        node_id: node_id.clone(),
                        name: name.to_string(),
                    });
                steps_and_values
                    .came_to
                    .graphics_pass_average_ms
                    .push(milliseconds(times.average.as_nanos() as u64));
            }
        }
        steps_and_values
    }

    fn add_those_of_one_name(
        &mut self,
        node_id: &str,
        of_one_name: &BlocksAndValuesOfOneNameBoardEntry,
        second_end_ns: u64,
    ) {
        let Some(name) = of_one_name.name_written() else {
            return;
        };
        let name = NameANodeGaveOnTheWire {
            node_id: node_id.to_owned(),
            name,
        };
        let Self { listed, came_to } = self;
        if let Some(value) = of_one_name.last_value() {
            listed.values.push(name.clone());
            came_to.last_value.push(value);
        }
        if of_one_name.a_block_finished() {
            listed.steps.push(name);
            let blocks = of_one_name.in_the_second_that_ended_at(second_end_ns);
            let total = |ns: Option<u64>| ns.map_or(0.0, milliseconds);
            came_to.times.push(blocks.map_or(0, |blocks| blocks.blocks));
            came_to
                .median_ms
                .push(blocks.map(|blocks| milliseconds(blocks.median_ns())));
            came_to
                .longest_ms
                .push(blocks.map(|blocks| milliseconds(blocks.longest_ns)));
            came_to
                .total_ms
                .push(total(blocks.map(|blocks| blocks.total_ns)));
            came_to
                .own_ms
                .push(total(blocks.map(|blocks| blocks.own_ns)));
        }
    }
}
