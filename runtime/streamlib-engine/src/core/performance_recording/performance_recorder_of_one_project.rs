// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::{Mutex, RwLock};
use uuid::Uuid;

use super::finished_node_run::{
    FinishedNodeRun, FinishedNodeRunsAwaitingTheirFile, TickOfARecordedRun,
};
use super::thread_processor_time::processor_time_of_this_thread_ns;
use crate::core::context::ProjectClock;
use crate::core::execution::continuous_schedule::tick_of_the_run_in_progress;
use crate::core::media_clock::MediaClock;

/// The row a node's runs are shown on in every recording of its project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct RowOfANodeInRecordings(pub(super) u32);

/// The node a row of a project's recordings is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NodeOfARow {
    pub(super) node_uuid: Option<Uuid>,
    /// Its path of names from the project's root.
    pub(super) node_name: String,
}

/// What the threads running one project's nodes hand their finished runs to, kept across the
/// project's loads so a recording goes on through a reload.
#[derive(Debug, Default)]
pub(crate) struct PerformanceRecorderOfOneProject {
    /// Whether `finished_node_runs_of_the_recording` holds a recording's, read before anything
    /// is measured.
    a_recording_is_under_way: AtomicBool,
    finished_node_runs_of_the_recording: RwLock<Option<Arc<FinishedNodeRunsAwaitingTheirFile>>>,
    /// The node of each row, a row's number its place here.
    node_of_each_row: Mutex<Vec<NodeOfARow>>,
}

impl PerformanceRecorderOfOneProject {
    /// The row of the node `node_name`: the one it had before, when it is made anew.
    pub(crate) fn row_of_the_node(
        &self,
        node_uuid: Option<Uuid>,
        node_name: &str,
    ) -> RowOfANodeInRecordings {
        let mut node_of_each_row = self.node_of_each_row.lock();
        let its_place = node_of_each_row
            .iter()
            .position(|node| node.node_uuid == node_uuid && node.node_name == node_name)
            .unwrap_or_else(|| {
                node_of_each_row.push(NodeOfARow {
                    node_uuid,
                    node_name: node_name.to_owned(),
                });
                node_of_each_row.len() - 1
            });
        RowOfANodeInRecordings(its_place as u32)
    }

    pub(super) fn node_of_the_row(&self, row: RowOfANodeInRecordings) -> Option<NodeOfARow> {
        self.node_of_each_row.lock().get(row.0 as usize).cloned()
    }

    /// Run `run`, one run of the node of `row`, recording it when the project is recorded as it
    /// begins and still is as it finishes.
    pub(crate) fn record_a_run_of_the_node<R>(
        &self,
        row: RowOfANodeInRecordings,
        project_clock: &ProjectClock,
        run: impl FnOnce() -> R,
    ) -> R {
        if !self.a_recording_is_under_way.load(Ordering::Relaxed) {
            return run();
        }
        let tick = tick_of_the_run_in_progress()
            .map(|tick| TickOfARecordedRun::of_a_run_on(tick, project_clock));
        let processor_time_before_ns = processor_time_of_this_thread_ns();
        let began_at_ns = MediaClock::now().as_nanos() as u64;
        let outcome = run();
        let elapsed_ns = (MediaClock::now().as_nanos() as u64).saturating_sub(began_at_ns);
        let thread_processor_time_ns = processor_time_of_this_thread_ns()
            .zip(processor_time_before_ns)
            .map(|(after_ns, before_ns)| after_ns.saturating_sub(before_ns));
        if let Some(finished_node_runs) = self.finished_node_runs_of_the_recording.read().as_ref() {
            finished_node_runs.hold_or_count_as_lost(FinishedNodeRun {
                row,
                began_at_ns,
                elapsed_ns,
                thread_processor_time_ns,
                tick,
            });
        }
        outcome
    }

    #[cfg(test)]
    pub(super) fn is_recorded(&self) -> bool {
        self.a_recording_is_under_way.load(Ordering::Relaxed)
    }

    /// Hand every run that begins from now on to `finished_node_runs` as it finishes.
    pub(super) fn hand_each_finished_run_to(
        &self,
        finished_node_runs: Arc<FinishedNodeRunsAwaitingTheirFile>,
    ) {
        *self.finished_node_runs_of_the_recording.write() = Some(finished_node_runs);
        self.a_recording_is_under_way.store(true, Ordering::Relaxed);
    }

    /// Hand no more runs to a recording: once this returns, none is being handed over.
    pub(super) fn hand_no_more_finished_runs(&self) {
        self.a_recording_is_under_way
            .store(false, Ordering::Relaxed);
        *self.finished_node_runs_of_the_recording.write() = None;
    }
}
