// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The named timings a node reports, such as its frame and each pass of it,
//! averaged over a second: what `graph` shows in the node's `metrics`.
//!
//! A node its helper process hosts reports through its helper, which writes
//! each second's averages on its loss-count board; a node in this process
//! reports onto a [`NodeTimingsReportedInThisProcess`] its metrics hold.

use parking_lot::Mutex;
use streamlib_ipc_types::{
    BYTES_ONE_NODE_TIMING_NAME_HOLDS, HelperProcessNodeTimingsBoardEntry,
    NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS,
};

use crate::core::error::{Error, Result};
use crate::core::media_clock::MediaClock;

/// How long a node's timings are averaged over.
pub const NODE_TIMINGS_AVERAGED_OVER_NS: u64 = 1_000_000_000;

/// How long after a second's averages were taken `graph` still shows them:
/// past it the node has stopped reporting, and its last averages are stale.
pub const NODE_TIMINGS_SHOWN_FOR_NS: u64 = 2 * NODE_TIMINGS_AVERAGED_OVER_NS;

/// Whether averages taken at `taken_at_monotonic_ns` are still shown at
/// `now_monotonic_ns`.
pub fn node_timings_taken_at_are_still_shown(
    taken_at_monotonic_ns: u64,
    now_monotonic_ns: u64,
) -> bool {
    now_monotonic_ns.saturating_sub(taken_at_monotonic_ns) <= NODE_TIMINGS_SHOWN_FOR_NS
}

/// One named timing's sum and count over the second under way.
struct NodeTimingBeingAveraged {
    name: String,
    sum_ms: f64,
    reports: u32,
}

/// The second under way of a node's timings: each name's sum and count, in the
/// order the node first reported it, and when the second started.
#[derive(Default)]
pub struct NodeTimingsAveragedOverASecond {
    timings: Vec<NodeTimingBeingAveraged>,
    second_started_at_monotonic_ns: Option<u64>,
}

impl NodeTimingsAveragedOverASecond {
    /// Add that the node spent `spent_ms` milliseconds on what `name` names.
    /// Refused for a name a board entry cannot hold, a new name past the names
    /// an entry holds, and a time that is negative or not a number.
    pub fn add_a_report(&mut self, name: &str, spent_ms: f64) -> Result<()> {
        if !HelperProcessNodeTimingsBoardEntry::holds_the_name(name) {
            return Err(Error::Configuration(format!(
                "a node timing's name is 1 to {BYTES_ONE_NODE_TIMING_NAME_HOLDS} bytes of UTF-8 \
                 with no zero byte; {name:?} is not"
            )));
        }
        if !spent_ms.is_finite() || spent_ms < 0.0 {
            return Err(Error::Configuration(format!(
                "the node timing '{name}' is a time of zero or more milliseconds, not {spent_ms}"
            )));
        }
        match self.timings.iter_mut().find(|timing| timing.name == name) {
            Some(timing) => {
                timing.sum_ms += spent_ms;
                timing.reports += 1;
            }
            None if self.timings.len() >= NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS => {
                return Err(Error::Configuration(format!(
                    "a node reports at most {NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS} \
                     named timings over its run; '{name}' would be one more"
                )));
            }
            None => self.timings.push(NodeTimingBeingAveraged {
                name: name.to_string(),
                sum_ms: spent_ms,
                reports: 1,
            }),
        }
        Ok(())
    }

    /// Once a second has passed since the second under way started, hand back
    /// each name reported in it with its average, in the order the node first
    /// reported each, and start the next second; `None` before then.
    pub fn the_seconds_averages_if_it_ended(
        &mut self,
        now_monotonic_ns: u64,
    ) -> Option<Vec<(String, f64)>> {
        let second_started_at = *self
            .second_started_at_monotonic_ns
            .get_or_insert(now_monotonic_ns);
        if now_monotonic_ns.saturating_sub(second_started_at) < NODE_TIMINGS_AVERAGED_OVER_NS {
            return None;
        }
        let averages = self
            .timings
            .iter_mut()
            .filter(|timing| timing.reports > 0)
            .map(|timing| {
                let average = (
                    timing.name.clone(),
                    timing.sum_ms / f64::from(timing.reports),
                );
                timing.sum_ms = 0.0;
                timing.reports = 0;
                average
            })
            .collect();
        self.second_started_at_monotonic_ns = Some(now_monotonic_ns);
        Some(averages)
    }
}

/// The timings a node in this process reports, and the last second's averages
/// `graph` shows.
#[derive(Default)]
pub struct NodeTimingsReportedInThisProcess {
    averaging: Mutex<NodeTimingsAveragedOverASecond>,
    /// The last second's averages and when they were taken.
    last_seconds_averages: Mutex<Option<(u64, Vec<(String, f64)>)>>,
}

impl std::fmt::Debug for NodeTimingsReportedInThisProcess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NodeTimingsReportedInThisProcess")
            .finish_non_exhaustive()
    }
}

impl NodeTimingsReportedInThisProcess {
    /// Note that the node spent `spent_ms` milliseconds on what `name` names;
    /// refused as [`NodeTimingsAveragedOverASecond::add_a_report`] refuses.
    pub fn note_a_node_timing(&self, name: &str, spent_ms: f64) -> Result<()> {
        self.note_a_node_timing_at(name, spent_ms, MediaClock::now().as_nanos() as u64)
    }

    /// [`Self::note_a_node_timing`] with the machine's monotonic time now
    /// given as `now_monotonic_ns`.
    pub fn note_a_node_timing_at(
        &self,
        name: &str,
        spent_ms: f64,
        now_monotonic_ns: u64,
    ) -> Result<()> {
        let averages = {
            let mut averaging = self.averaging.lock();
            averaging.add_a_report(name, spent_ms)?;
            averaging.the_seconds_averages_if_it_ended(now_monotonic_ns)
        };
        if let Some(averages) = averages {
            *self.last_seconds_averages.lock() = Some((now_monotonic_ns, averages));
        }
        Ok(())
    }

    /// The last second's averages, unless the node has stopped reporting.
    pub fn node_timings(&self) -> Vec<(String, f64)> {
        self.node_timings_at(MediaClock::now().as_nanos() as u64)
    }

    /// [`Self::node_timings`] at `now_monotonic_ns`.
    pub fn node_timings_at(&self, now_monotonic_ns: u64) -> Vec<(String, f64)> {
        match &*self.last_seconds_averages.lock() {
            Some((taken_at, averages))
                if node_timings_taken_at_are_still_shown(*taken_at, now_monotonic_ns) =>
            {
                averages.clone()
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u64 = NODE_TIMINGS_AVERAGED_OVER_NS;

    /// Fail-without-fix: show each report as it comes, or keep the last
    /// averages once the node stops, and `graph` shows a frame's time or a
    /// stale one rather than the last second's average.
    #[test]
    fn a_node_in_this_process_shows_each_seconds_averages_until_it_stops_reporting() {
        let timings = NodeTimingsReportedInThisProcess::default();
        timings.note_a_node_timing_at("frame", 10.0, 0).unwrap();
        timings
            .note_a_node_timing_at("frame", 14.0, SECOND / 2)
            .unwrap();
        assert!(timings.node_timings_at(SECOND / 2).is_empty());

        timings
            .note_a_node_timing_at("frame", 12.0, SECOND)
            .unwrap();
        assert_eq!(
            timings.node_timings_at(SECOND),
            vec![("frame".to_string(), 12.0)]
        );

        assert!(
            timings
                .node_timings_at(SECOND + NODE_TIMINGS_SHOWN_FOR_NS + 1)
                .is_empty(),
            "a node that stopped reporting shows no stale averages"
        );
    }

    #[test]
    fn a_node_in_this_process_is_refused_what_a_helpers_board_would_refuse() {
        let timings = NodeTimingsReportedInThisProcess::default();
        assert!(timings.note_a_node_timing_at("", 1.0, 0).is_err());
        assert!(timings.note_a_node_timing_at("frame\0x", 1.0, 0).is_err());
        assert!(
            timings
                .note_a_node_timing_at("frame", f64::INFINITY, 0)
                .is_err()
        );
    }
}
