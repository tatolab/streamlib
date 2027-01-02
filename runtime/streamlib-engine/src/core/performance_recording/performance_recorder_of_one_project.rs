// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, HashMap};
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
use super::finished_graphics_passes::RunGraphicsWorkIsFor;
use super::finished_node_run::{
    FinishedNodeRun, MeasuredNodeRun, TickOfARecordedRun, measure_a_node_run,
    measure_when_a_node_ran,
};
use super::messages_of_a_node::{
    MarkedMessage, MarkedMessageOfANode, TakesTheMarkedMessagesOfANode,
};
use super::processes_of_the_project::WhoseProcess;
use super::shader_builds_under_way::{ShaderBuildByThisThread, ShaderBuildsUnderWay};
use super::threads_of_the_project_on_their_cores::ThreadOfANode;
use super::what_each_node_did_lately::{
    PicturesFinishedLately, ProjectTickOfARun, WhatANodeDidInATick, WhatEachNodeDidLately,
};
use super::work_read_off_helper_boards::{WhatAHelperWrote, WorkReadOffHelperBoards};
use crate::core::context::ProjectClock;
use crate::core::execution::continuous_schedule::tick_of_the_run_in_progress;
use crate::core::graph::NodeRunId;
use crate::core::live_performance::PastHourOfOneProject;
use crate::core::media_clock::MediaClock;
use crate::core::runtime::a_helper_process_group_is_registered;
use crate::iceoryx2::{
    CHANNEL_CHUNK_SEPARATOR, HelperProcessLossCountBoard, output_a_channel_of_the_node_is_of,
};

/// The row a node's runs are shown on in every recording of its project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct RowOfANodeInRecordings(pub(super) u32);

/// What a project calls one of its nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NodeAsItsProjectNamesIt {
    /// Its path of names from the project's root.
    pub(crate) node_name: String,
    /// The names of the shader nodes it evaluates joined into one, itself among them; `None` for a
    /// node that evaluates no other.
    pub(crate) shader_nodes_joined_on_it: Option<String>,
}

/// The node a row of a project's recordings is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NodeOfARow {
    /// Its latest run id, a new one each time the node is made anew.
    pub(super) node_run_id: NodeRunId,
    pub(super) node_uuid: Option<Uuid>,
    pub(super) named: NodeAsItsProjectNamesIt,
}

impl NodeOfARow {
    /// What its row goes by.
    pub(super) fn row_name(&self) -> &str {
        self.named
            .shader_nodes_joined_on_it
            .as_deref()
            .unwrap_or(&self.named.node_name)
    }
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
    /// The row each node, by UUID, was last given: it has another for each name it had.
    latest_row_of_each_node: Mutex<HashMap<Uuid, RowOfANodeInRecordings>>,
    /// The name of each function node that runs inside its readers' runs, by its run id.
    name_of_each_function_node: Mutex<HashMap<NodeRunId, Arc<str>>>,
    work_read_off_helper_boards: WorkReadOffHelperBoards,
    shader_builds_under_way: ShaderBuildsUnderWay,
    /// The number of the process each node that has its own last ran in.
    process_of_each_node: Mutex<BTreeMap<RowOfANodeInRecordings, u32>>,
    did_lately: Arc<WhatEachNodeDidLately>,
    /// The past hour of the project, which goes on through a reload too.
    past_hour: PastHourOfOneProject,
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

/// How far someone was told of a node's pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PicturesOfANodeToldSoFar {
    /// The node's, another once it was renamed; `None` for one that has not run yet.
    row: Option<RowOfANodeInRecordings>,
    of_its_first_runs: u64,
    /// Which start of the project they were of.
    start: u64,
}

/// The pictures of a node finished since those someone was told of.
#[derive(Debug)]
pub(crate) struct PicturesFinishedSince {
    pub(crate) finished: PicturesFinishedLately,
    /// Whether these do not go on from those told before.
    pub(crate) starts_over: bool,
    /// What is told once these are.
    pub(crate) told_so_far: PicturesOfANodeToldSoFar,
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
            .position(|node| node.node_uuid == node_uuid && node.named.node_name == node_name)
            .unwrap_or_else(|| {
                node_of_each_row.push(NodeOfARow {
                    node_run_id: node_run_id.clone(),
                    node_uuid,
                    named: NodeAsItsProjectNamesIt {
                        node_name: node_name.to_owned(),
                        shader_nodes_joined_on_it: None,
                    },
                });
                node_of_each_row.len() - 1
            });
        node_of_each_row[its_place].node_run_id = node_run_id.clone();
        let row = RowOfANodeInRecordings(its_place as u32);
        if let Some(node_uuid) = node_uuid {
            self.latest_row_of_each_node.lock().insert(node_uuid, row);
        }
        row
    }

    /// Name `row` after `shader_nodes`, which its node evaluates joined into one, or after its node
    /// alone for `None`.
    pub(crate) fn name_the_row_after_the_shader_nodes_joined_on_it(
        &self,
        row: RowOfANodeInRecordings,
        shader_nodes: Option<String>,
    ) {
        if let Some(node) = self.node_of_each_row.lock().get_mut(row.0 as usize) {
            node.named.shader_nodes_joined_on_it = shader_nodes;
        }
    }

    /// Name the function node `node_run_id`, which runs inside its readers' runs, `node_name`.
    pub(crate) fn name_a_function_node(&self, node_run_id: NodeRunId, node_name: &str) {
        self.name_of_each_function_node
            .lock()
            .insert(node_run_id, node_name.into());
    }

    /// Name each row's node and each function node as `name_of_the_node` answers now,
    /// one it does not know kept as it was.
    pub(super) fn name_each_node_anew(
        &self,
        name_of_the_node: impl Fn(&NodeRunId) -> Option<NodeAsItsProjectNamesIt>,
    ) {
        for node in self.node_of_each_row.lock().iter_mut() {
            if let Some(named) = name_of_the_node(&node.node_run_id) {
                node.named = named;
            }
        }
        for (node_run_id, node_name) in self.name_of_each_function_node.lock().iter_mut() {
            if let Some(named) = name_of_the_node(node_run_id) {
                *node_name = named.node_name.into();
            }
        }
    }

    /// Name `block_or_value` after its function node, where it is one a helper timed, which it goes
    /// by the run id of.
    fn name_the_function_node_of(&self, block_or_value: &mut FinishedBlockOrValueOfANode) {
        if let Some(node_name) = self
            .name_of_each_function_node
            .lock()
            .get(&*block_or_value.name)
        {
            block_or_value.name = Arc::clone(node_name);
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

    /// The row the node of the UUID `node_uuid` was last given.
    pub(crate) fn row_of_the_node_of(&self, node_uuid: Uuid) -> Option<RowOfANodeInRecordings> {
        self.latest_row_of_each_node.lock().get(&node_uuid).copied()
    }

    pub(super) fn node_of_the_row(&self, row: RowOfANodeInRecordings) -> Option<NodeOfARow> {
        self.node_of_each_row.lock().get(row.0 as usize).cloned()
    }

    /// Name the channel of `marked` by its sender's path of names, in place of the run id a channel
    /// goes by, where the project has that node.
    pub(super) fn name_the_sender_of(&self, marked: &mut MarkedMessage) {
        let named = self.node_of_each_row.lock().iter().find_map(|node| {
            output_a_channel_of_the_node_is_of(&marked.channel, node.node_run_id.as_str())
                .map(|output| format!("{}{CHANNEL_CHUNK_SEPARATOR}{output}", node.named.node_name))
        });
        if let Some(named) = named {
            marked.channel = named.into();
        }
    }

    /// Hold `event` for the recording under way, if one is.
    pub(super) fn hold_for_the_recording(&self, event: impl FnOnce() -> FinishedEventOfARecording) {
        self.with_the_recording_under_way(|finished_events| {
            finished_events.hold(event());
        });
    }

    /// Do `what` with the events of the recording under way, if one is, which does not end
    /// meanwhile.
    pub(super) fn with_the_recording_under_way(
        &self,
        what: impl FnOnce(&FinishedEventsAwaitingTheirFile),
    ) {
        if let Some(finished_events) = self.finished_events_of_the_recording.read().as_ref() {
            what(finished_events);
        }
    }

    pub(super) fn shader_builds_under_way(&self) -> &ShaderBuildsUnderWay {
        &self.shader_builds_under_way
    }

    /// This thread begins to build the shader or pipeline `name` for `runs`, until what this
    /// answers drops.
    pub(crate) fn this_thread_builds_a_shader_for<'a>(
        self: &Arc<Self>,
        runs: impl IntoIterator<Item = &'a RunGraphicsWorkIsFor>,
        name: String,
    ) -> ShaderBuildByThisThread {
        ShaderBuildByThisThread::begun(Arc::clone(self), runs, name)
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

    /// Run `run`, one run of the node of `row`, noting it among what each node did lately and
    /// recording it when the project is recorded as it begins and still is as it finishes, and
    /// answer what it answered beside how it ran.
    pub(crate) fn record_a_run_of_the_node<R>(
        &self,
        row: Option<RowOfANodeInRecordings>,
        project_clock: &ProjectClock,
        run: impl FnOnce() -> R,
    ) -> (R, MeasuredNodeRun) {
        if !self.a_recording_is_under_way() {
            let (outcome, measured) = measure_when_a_node_ran(project_clock, |_| run());
            if let Some(row) = row {
                self.did_lately.note_a_run(row, measured);
            }
            return (outcome, measured);
        }
        let (outcome, measured, messages) = measure_a_node_run(project_clock, run);
        let Some(row) = row else {
            return (outcome, measured);
        };
        self.did_lately.note_a_run(row, measured);
        self.hold_for_the_recording(|| {
            FinishedEventOfARecording::NodeRun(FinishedNodeRun {
                row,
                measured,
                messages,
            })
        });
        (outcome, measured)
    }

    /// The run of the node `node_run_id` on the tick `beat_tick` of the project's beat, whose
    /// graphics work this thread is about to submit. `None` for a node the project has no row for.
    pub(crate) fn run_graphics_work_is_for(
        &self,
        node_run_id: &str,
        beat_tick: Option<i64>,
    ) -> Option<RunGraphicsWorkIsFor> {
        Some(self.run_of_the_row(
            self.row_of_the_node_running_as(node_run_id)?,
            beat_tick,
            |index, project_clock| TickOfARecordedRun::of_the_beat_of(project_clock, index),
        ))
    }

    /// The run of the node of `row` in progress on this thread, which is about to do graphics work
    /// for it, or what the thread does between its runs.
    pub(super) fn run_in_progress_on_this_thread_of_the_node_of(
        &self,
        row: RowOfANodeInRecordings,
    ) -> RunGraphicsWorkIsFor {
        self.run_of_the_row(
            row,
            tick_of_the_run_in_progress(),
            TickOfARecordedRun::of_a_run_on,
        )
    }

    fn run_of_the_row<Tick>(
        &self,
        row: RowOfANodeInRecordings,
        tick: Option<Tick>,
        as_recorded: impl FnOnce(Tick, &ProjectClock) -> TickOfARecordedRun,
    ) -> RunGraphicsWorkIsFor {
        let finished_events = self
            .a_recording_is_under_way()
            .then(|| self.finished_events_of_the_recording.read().clone())
            .flatten();
        let tick = tick
            .zip(self.project_clock_its_helpers_read.lock().upgrade())
            .map(|(tick, project_clock)| as_recorded(tick, &project_clock));
        RunGraphicsWorkIsFor {
            finished_events,
            did_lately: Arc::clone(&self.did_lately),
            row,
            tick,
        }
    }

    /// Note the runs every helper wrote since this last did among what each node did lately, and
    /// let go of what is more than a minute old.
    pub(crate) fn note_what_the_helpers_ran_lately(&self) {
        self.work_read_off_helper_boards
            .take_the_runs_since_this_last_did(|row, ran| self.did_lately.note_a_run(row, ran));
        self.did_lately
            .let_go_of_what_is_old(MediaClock::now().as_nanos() as u64);
    }

    /// The thread each node last ran on, a helper's by the runs it wrote until now.
    pub(super) fn threads_of_the_nodes(&self) -> Vec<ThreadOfANode> {
        self.note_what_the_helpers_ran_lately();
        self.did_lately.threads_of_the_nodes()
    }

    /// The project's past hour.
    pub(crate) fn past_hour(&self) -> &PastHourOfOneProject {
        &self.past_hour
    }

    /// The pictures the node of the UUID `node_uuid` finished since those `told_so_far` tells of,
    /// of the runs noted by now: a helper's by [`Self::note_what_the_helpers_ran_lately`].
    pub(crate) fn pictures_finished_since(
        &self,
        node_uuid: Uuid,
        told_so_far: Option<PicturesOfANodeToldSoFar>,
    ) -> PicturesFinishedSince {
        let start = self.did_lately.starts_so_far();
        let row = self.row_of_the_node_of(node_uuid);
        let told_so_far = told_so_far.filter(|told| told.start == start && told.row == row);
        let after_runs = told_so_far.map_or(0, |told| told.of_its_first_runs);
        let finished = row.map_or_else(PicturesFinishedLately::default, |row| {
            self.did_lately
                .pictures_of(row, after_runs, MediaClock::now().as_nanos() as u64)
        });
        PicturesFinishedSince {
            starts_over: told_so_far.is_none(),
            told_so_far: PicturesOfANodeToldSoFar {
                row,
                of_its_first_runs: finished.of_its_first_runs,
                start,
            },
            finished,
        }
    }

    /// What each node did in the tick `tick`, if in the last minute, by when it began, with the
    /// UUID and the path of names of each.
    pub(crate) fn what_ran_lately_in(
        &self,
        tick: ProjectTickOfARun,
    ) -> Vec<(WhatANodeDidInATick, Uuid, String)> {
        self.note_what_the_helpers_ran_lately();
        self.did_lately
            .what_ran_in(tick)
            .into_iter()
            .filter_map(|did| {
                let node = self.node_of_the_row(did.row)?;
                Some((did, node.node_uuid?, node.named.node_name))
            })
            .collect()
    }

    /// Whether the project is recorded now.
    pub(crate) fn a_recording_is_under_way(&self) -> bool {
        self.a_recording_is_under_way.load(Ordering::Relaxed)
    }

    /// Whether the project is recorded now into a recording that counts each mesh by itself.
    pub(crate) fn a_recording_counts_each_mesh(&self) -> bool {
        self.a_recording_is_under_way()
            && self
                .finished_events_of_the_recording
                .read()
                .as_ref()
                .is_some_and(|finished_events| finished_events.graphics_work().each_mesh)
    }

    /// Tell the helpers reading `project_clock`, the clock of a load of the project that starts
    /// now, whether the project is recorded, now and each time that changes.
    pub(crate) fn tell_the_helpers_reading(&self, project_clock: &Arc<ProjectClock>) {
        let mut project_clock_its_helpers_read = self.project_clock_its_helpers_read.lock();
        *project_clock_its_helpers_read = Arc::downgrade(project_clock);
        self.note_what_the_helpers_ran_lately();
        self.did_lately.start_over();
        self.publish_whether_a_recording_is_under_way_on(&project_clock_its_helpers_read);
    }

    /// Take what the node of `row` finishes off `board`: the board of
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

    /// Take `process_id` as the process the node of `row` runs in from now on.
    pub(crate) fn the_node_runs_in_the_process(
        &self,
        row: RowOfANodeInRecordings,
        process_id: u32,
    ) {
        self.process_of_each_node.lock().insert(row, process_id);
    }

    /// The runtime's process and each a node runs in now.
    pub(super) fn processes_of_the_project(&self) -> BTreeMap<WhoseProcess, u32> {
        let mut process_of_each_node = self.process_of_each_node.lock();
        // Once one is reaped, another may have its number.
        process_of_each_node
            .retain(|_, process_id| a_helper_process_group_is_registered(*process_id as i32));
        std::iter::once((WhoseProcess::TheRuntimes, std::process::id()))
            .chain(
                process_of_each_node
                    .iter()
                    .map(|(&row, &process_id)| (WhoseProcess::OfTheNode(row), process_id)),
            )
            .collect()
    }

    /// Hand `finished_events` everything the project's helpers wrote since this
    /// last did.
    pub(super) fn hand_what_every_helper_wrote_to(
        &self,
        finished_events: &FinishedEventsAwaitingTheirFile,
    ) {
        let lost =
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
                        WhatAHelperWrote::BlockOrValue(mut block_or_value) => {
                            self.name_the_function_node_of(&mut block_or_value);
                            FinishedEventOfARecording::BlockOrValue(Box::new(block_or_value))
                        }
                    });
                });
        finished_events.count_lost(lost);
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
        self.shader_builds_under_way
            .hold_each_as_a_recording_ends(|| self.finished_events_of_the_recording.write().take());
    }
}
