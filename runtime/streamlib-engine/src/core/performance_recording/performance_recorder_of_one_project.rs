// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::{Mutex, RwLock};
use uuid::Uuid;

use super::blocks_and_values_of_a_node::{
    FinishedBlockOrValue, FinishedBlockOrValueOfANode, ProcessOfANodesBlocks,
    TakesTheBlocksAndValuesOfANode,
};
use super::finished_events_awaiting_their_file::{
    FinishedEventOfARecording, FinishedEventsAwaitingTheirFile,
};
use super::finished_graphics_passes::RecordedRunGraphicsWorkIsFor;
use super::finished_node_run::{
    FinishedNodeRun, MeasuredNodeRun, TickOfARecordedRun, measure_a_node_run,
};
use super::messages_of_a_node::{
    MarkedMessage, MarkedMessageOfANode, TakesTheMarkedMessagesOfANode,
};
use super::work_read_off_helper_boards::{WhatAHelperWrote, WorkReadOffHelperBoards};
use crate::core::context::ProjectClock;
use crate::core::graph::NodeRunId;
use crate::iceoryx2::{
    CHANNEL_CHUNK_SEPARATOR, HelperProcessLossCountBoard, output_a_channel_of_the_node_is_of,
};

/// The row a node's runs are shown on in every recording of its project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct RowOfANodeInRecordings(pub(super) u32);

/// The node a row of a project's recordings is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NodeOfARow {
    /// Its latest run id, a new one each time the node is made anew.
    pub(super) node_run_id: NodeRunId,
    pub(super) node_uuid: Option<Uuid>,
    /// Its path of names from the project's root.
    pub(super) node_name: String,
}

/// What the threads running one project's nodes hand their finished runs to, kept across the
/// project's loads so a recording goes on through a reload.
#[derive(Debug, Default)]
pub(crate) struct PerformanceRecorderOfOneProject {
    /// Whether `finished_events_of_the_recording` holds a recording's, read before anything
    /// is measured.
    a_recording_is_under_way: AtomicBool,
    finished_events_of_the_recording: RwLock<Option<Arc<FinishedEventsAwaitingTheirFile>>>,
    /// The node of each row, a row's number its place here.
    node_of_each_row: Mutex<Vec<NodeOfARow>>,
    work_read_off_helper_boards: WorkReadOffHelperBoards,
    /// The clock of the project's latest load, which carries to its helpers whether it is
    /// recorded.
    project_clock_its_helpers_read: Mutex<Weak<ProjectClock>>,
}

/// Records the blocks and values of the node of `row`, which runs in this process.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TakesTheBlocksAndValuesOfARow<'recorder> {
    pub(crate) recorder: &'recorder PerformanceRecorderOfOneProject,
    pub(crate) row: RowOfANodeInRecordings,
}

impl TakesTheBlocksAndValuesOfANode for TakesTheBlocksAndValuesOfARow<'_> {
    fn take(&self, _name_number: u32, name: &Arc<str>, finished: FinishedBlockOrValue) {
        self.recorder.hold_for_the_recording(|| {
            FinishedEventOfARecording::BlockOrValue(Box::new(FinishedBlockOrValueOfANode {
                row: self.row,
                process: ProcessOfANodesBlocks::ThisOne,
                name: Arc::clone(name),
                finished,
            }))
        });
    }
}

/// Records the marked messages of the node of `row`, which runs in this process.
#[derive(Debug)]
pub(crate) struct TakesTheMarkedMessagesOfARow {
    pub(crate) recorder: Arc<PerformanceRecorderOfOneProject>,
    pub(crate) row: RowOfANodeInRecordings,
}

impl TakesTheMarkedMessagesOfANode for TakesTheMarkedMessagesOfARow {
    fn its_project_is_recorded(&self) -> bool {
        self.recorder.a_recording_is_under_way()
    }

    fn take(&self, marked: MarkedMessage) {
        self.recorder.hold_for_the_recording(|| {
            FinishedEventOfARecording::MarkedMessage(Box::new(MarkedMessageOfANode {
                row: self.row,
                marked,
            }))
        });
    }
}

impl PerformanceRecorderOfOneProject {
    /// The row of the node `node_name`: the one it had before, when it is made anew.
    pub(crate) fn row_of_the_node(
        &self,
        node_run_id: &NodeRunId,
        node_uuid: Option<Uuid>,
        node_name: &str,
    ) -> RowOfANodeInRecordings {
        let mut node_of_each_row = self.node_of_each_row.lock();
        let its_place = node_of_each_row
            .iter()
            .position(|node| node.node_uuid == node_uuid && node.node_name == node_name)
            .unwrap_or_else(|| {
                node_of_each_row.push(NodeOfARow {
                    node_run_id: node_run_id.clone(),
                    node_uuid,
                    node_name: node_name.to_owned(),
                });
                node_of_each_row.len() - 1
            });
        node_of_each_row[its_place].node_run_id = node_run_id.clone();
        RowOfANodeInRecordings(its_place as u32)
    }

    /// Name each row's node as `name_of_the_node` answers now, one it does not know kept as it was.
    pub(super) fn name_each_node_anew(
        &self,
        name_of_the_node: impl Fn(&NodeRunId) -> Option<String>,
    ) {
        for node in self.node_of_each_row.lock().iter_mut() {
            if let Some(node_name) = name_of_the_node(&node.node_run_id) {
                node.node_name = node_name;
            }
        }
    }

    /// The row of the node whose latest run id is `node_run_id`.
    pub(super) fn row_of_the_node_running_as(
        &self,
        node_run_id: &str,
    ) -> Option<RowOfANodeInRecordings> {
        self.node_of_each_row
            .lock()
            .iter()
            .position(|node| node.node_run_id == node_run_id)
            .map(|its_place| RowOfANodeInRecordings(its_place as u32))
    }

    pub(super) fn node_of_the_row(&self, row: RowOfANodeInRecordings) -> Option<NodeOfARow> {
        self.node_of_each_row.lock().get(row.0 as usize).cloned()
    }

    /// Name the channel of `marked` by its sender's path of names, in place of the run id a channel
    /// goes by, where the project has that node.
    pub(super) fn name_the_sender_of(&self, marked: &mut MarkedMessage) {
        let named = self.node_of_each_row.lock().iter().find_map(|node| {
            output_a_channel_of_the_node_is_of(&marked.channel, node.node_run_id.as_str())
                .map(|output| format!("{}{CHANNEL_CHUNK_SEPARATOR}{output}", node.node_name))
        });
        if let Some(named) = named {
            marked.channel = named.into();
        }
    }

    /// Hold `event` for the recording under way, if one is.
    pub(super) fn hold_for_the_recording(&self, event: impl FnOnce() -> FinishedEventOfARecording) {
        if let Some(finished_events) = self.finished_events_of_the_recording.read().as_ref() {
            finished_events.hold(event());
        }
    }

    /// Hold `event` for the recording `finished_events` await the file of, answering whether they
    /// do: not once it ended, nor while its thread is behind.
    pub(super) fn hold_for_the_recording_of(
        &self,
        finished_events: &Arc<FinishedEventsAwaitingTheirFile>,
        event: FinishedEventOfARecording,
    ) -> bool {
        // Held locked, so the recording does not end between the two.
        let under_way = self.finished_events_of_the_recording.read();
        under_way
            .as_ref()
            .is_some_and(|under_way| Arc::ptr_eq(under_way, finished_events))
            && finished_events.hold(event)
    }

    /// Run `run`, one run of the node of `row`, recording it when the project is recorded as it
    /// begins and still is as it finishes.
    pub(crate) fn record_a_run_of_the_node<R>(
        &self,
        row: RowOfANodeInRecordings,
        project_clock: &ProjectClock,
        run: impl FnOnce() -> R,
    ) -> R {
        if !self.a_recording_is_under_way() {
            return run();
        }
        let (outcome, measured, messages) = measure_a_node_run(project_clock, run);
        self.hold_for_the_recording(|| {
            FinishedEventOfARecording::NodeRun(FinishedNodeRun {
                row,
                measured,
                messages,
            })
        });
        outcome
    }

    /// The run of the node `node_run_id` on the tick `beat_tick` of the project's beat, whose
    /// graphics work this thread is about to submit. `None` while the project is not recorded.
    pub(crate) fn recorded_run_graphics_work_is_for(
        &self,
        node_run_id: &str,
        beat_tick: Option<i64>,
    ) -> Option<RecordedRunGraphicsWorkIsFor> {
        if !self.a_recording_is_under_way() {
            return None;
        }
        let finished_events = Arc::clone(self.finished_events_of_the_recording.read().as_ref()?);
        let row = self.row_of_the_node_running_as(node_run_id)?;
        let tick = beat_tick
            .zip(self.project_clock_its_helpers_read.lock().upgrade())
            .map(|(index, project_clock)| {
                TickOfARecordedRun::of_the_beat_of(&*project_clock, index)
            });
        Some(RecordedRunGraphicsWorkIsFor {
            finished_events,
            row,
            tick,
        })
    }

    /// Whether the project is recorded now.
    pub(crate) fn a_recording_is_under_way(&self) -> bool {
        self.a_recording_is_under_way.load(Ordering::Relaxed)
    }

    /// Tell the helpers reading `project_clock`, the clock of a load of the project that starts
    /// now, whether the project is recorded, now and each time that changes.
    pub(crate) fn tell_the_helpers_reading(&self, project_clock: &Arc<ProjectClock>) {
        let mut project_clock_its_helpers_read = self.project_clock_its_helpers_read.lock();
        *project_clock_its_helpers_read = Arc::downgrade(project_clock);
        self.publish_whether_a_recording_is_under_way_on(&project_clock_its_helpers_read);
    }

    /// Take what the node of `row` finishes off `board` while the project is recorded: the board of
    /// a helper about to start, which runs the node in a process of its own.
    pub(crate) fn take_the_work_of_the_node_off(
        &self,
        row: RowOfANodeInRecordings,
        board: &Arc<HelperProcessLossCountBoard>,
    ) {
        self.work_read_off_helper_boards.take_the_work_of_a_row_off(
            row,
            board,
            &self.a_recording_is_under_way,
        );
    }

    /// Hand `finished_events` everything the project's helpers wrote since this
    /// last did.
    pub(super) fn hand_what_every_helper_wrote_to(
        &self,
        finished_events: &FinishedEventsAwaitingTheirFile,
    ) {
        let overwritten =
            self.work_read_off_helper_boards
                .take_all_that_waits(|row, written| {
                    finished_events.hold(match written {
                        WhatAHelperWrote::Run(run, messages) => {
                            FinishedEventOfARecording::NodeRun(FinishedNodeRun {
                                row,
                                measured: MeasuredNodeRun::as_a_helper_wrote_it(run),
                                messages,
                            })
                        }
                        WhatAHelperWrote::MarkedMessage(marked) => {
                            FinishedEventOfARecording::MarkedMessage(Box::new(
                                MarkedMessageOfANode { row, marked },
                            ))
                        }
                        WhatAHelperWrote::BlockOrValue(block_or_value) => {
                            FinishedEventOfARecording::BlockOrValue(Box::new(block_or_value))
                        }
                    });
                });
        finished_events.count_lost(overwritten);
    }

    /// Keep no helper's board for a recording any longer.
    pub(super) fn let_go_of_every_helper_board(&self) {
        self.work_read_off_helper_boards.let_go_of_every_board();
    }

    fn tell_the_helpers_whether_a_recording_is_under_way(&self) {
        self.publish_whether_a_recording_is_under_way_on(
            &self.project_clock_its_helpers_read.lock(),
        );
    }

    /// Publish it as it stands on the clock the caller holds locked, so a load and a recording
    /// that begin or end together never leave the older answer published last.
    fn publish_whether_a_recording_is_under_way_on(
        &self,
        project_clock_its_helpers_read: &Weak<ProjectClock>,
    ) {
        if let Some(project_clock) = project_clock_its_helpers_read.upgrade() {
            project_clock.tell_its_helpers_whether_the_project_is_recorded(
                self.a_recording_is_under_way.load(Ordering::Relaxed),
            );
        }
    }

    /// Hand every run that begins from now on to `finished_events` as it finishes.
    pub(super) fn hand_each_finished_run_to(
        &self,
        finished_events: Arc<FinishedEventsAwaitingTheirFile>,
    ) {
        *self.finished_events_of_the_recording.write() = Some(finished_events);
        self.work_read_off_helper_boards
            .hold_every_board_as_a_recording_begins(&self.a_recording_is_under_way);
        self.tell_the_helpers_whether_a_recording_is_under_way();
    }

    /// Hand no more runs to a recording: once this returns, none is being handed over.
    pub(super) fn hand_no_more_finished_runs(&self) {
        self.a_recording_is_under_way
            .store(false, Ordering::Relaxed);
        self.tell_the_helpers_whether_a_recording_is_under_way();
        *self.finished_events_of_the_recording.write() = None;
    }
}
