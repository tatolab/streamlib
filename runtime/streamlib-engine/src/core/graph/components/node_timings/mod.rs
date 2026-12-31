// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks a node times, the timings it reports and its values, by name: what `graph` shows in
//! the node's `metrics` and the live performance of its project tells.
//!
//! A node its helper process hosts has them on its helper's loss-count board; a node in this
//! process on a [`NodeTimingsReportedInThisProcess`] its metrics hold.

use parking_lot::Mutex;
use streamlib_ipc_types::{BlocksAndValuesOfOneNameBoardEntry, RunsOfANodeBySecondBoardEntry};

use crate::core::live_performance::{
    NANOSECONDS_IN_A_SECOND, RunsOfANodeCountedBySecond, the_end_of_the_second_last_ended_by,
};
use crate::core::performance_recording::{BlocksAndValuesOfANode, MeasuredNodeRun};

/// Each name of `of_each_name` a block finished under in the newest whole second any did, with the
/// blocks' average in milliseconds, in the order given; none where that second ended over two
/// seconds before `now_monotonic_ns`, when the node has stopped timing blocks.
pub(crate) fn average_of_each_name_in_the_newest_second_ended_by(
    now_monotonic_ns: u64,
    of_each_name: &[BlocksAndValuesOfOneNameBoardEntry],
) -> Vec<(String, f64)> {
    let last_ended_at_ns = the_end_of_the_second_last_ended_by(now_monotonic_ns);
    [
        last_ended_at_ns,
        last_ended_at_ns.saturating_sub(NANOSECONDS_IN_A_SECOND),
    ]
    .into_iter()
    .map(|second_end_ns| {
        of_each_name
            .iter()
            .filter_map(|of_one_name| {
                let blocks = of_one_name.in_the_second_that_ended_at(second_end_ns)?;
                let average_ms = blocks.total_ns as f64 / blocks.blocks as f64 / 1_000_000.0;
                Some((of_one_name.name_written()?, average_ms))
            })
            .collect::<Vec<_>>()
    })
    .find(|averages| !averages.is_empty())
    .unwrap_or_default()
}

/// The blocks, timings and values of a node in this process, and the node's runs as they are timed
/// whatever it reports.
#[derive(Default)]
pub struct NodeTimingsReportedInThisProcess {
    pub(crate) blocks_and_values: BlocksAndValuesOfANode,
    runs_by_second: Mutex<RunsOfANodeCountedBySecond>,
}

impl std::fmt::Debug for NodeTimingsReportedInThisProcess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NodeTimingsReportedInThisProcess")
            .finish_non_exhaustive()
    }
}

impl NodeTimingsReportedInThisProcess {
    /// Count a run of the node that just finished.
    pub(crate) fn count_a_run(&self, ran: &MeasuredNodeRun) {
        self.runs_by_second.lock().count(ran);
    }

    /// The node's runs in each of the last seconds.
    pub(crate) fn runs_by_second(&self) -> RunsOfANodeBySecondBoardEntry {
        self.runs_by_second.lock().by_second()
    }
}

#[cfg(test)]
mod tests;
