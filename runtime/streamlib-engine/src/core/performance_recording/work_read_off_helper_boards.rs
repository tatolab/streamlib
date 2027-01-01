// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::Mutex;
use streamlib_ipc_types::{HelperProcessBlockOrValueOfItsNode, HelperProcessFinishedNodeRun};

use super::blocks_and_values_of_a_node::{
    BlockOrValue, FinishedBlockOrValue, FinishedBlockOrValueOfANode, HowABlockEnded, OTHER_NAMES,
    ProcessOfANodesBlocks,
};
use super::finished_node_run::MeasuredNodeRun;
use super::messages_of_a_node::{MarkedMessage, MessagesOfARun};
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use crate::core::media_clock::MediaClock;
use crate::iceoryx2::HelperProcessLossCountBoard;

/// What a helper wrote on its board for the recording its project is under.
pub(super) enum WhatAHelperWrote<'written> {
    Run(&'written HelperProcessFinishedNodeRun, MessagesOfARun),
    MarkedMessage(MarkedMessage),
    BlockOrValue(FinishedBlockOrValueOfANode),
}

/// The board one helper writes its node's runs, blocks and values on, and how far they were taken
/// off it.
struct HelperBoardOfARow {
    row: RowOfANodeInRecordings,
    board: Weak<HelperProcessLossCountBoard>,
    /// The board while the project is recorded, so one whose helper died or was replaced is there
    /// until its last runs are taken.
    held_for_the_recording: Option<Arc<HelperProcessLossCountBoard>>,
    runs_taken: u64,
    /// How many of its runs were taken for what each node did lately.
    runs_taken_for_lately: u64,
    blocks_and_values_taken: u64,
    /// How many the helper had left out as this last asked.
    blocks_and_values_left_out: u32,
    messages_taken: u64,
    /// The messages taken of each run that is not taken yet, by when it began.
    messages_of_runs_to_come: BTreeMap<u64, MessagesOfARun>,
    blocks_and_values_named: BlocksAndValuesOfOneHelper,
}

/// Says whose the blocks and values on one helper's board are, by name.
struct BlocksAndValuesOfOneHelper {
    row: RowOfANodeInRecordings,
    /// The helper's number among those of the project.
    number: u32,
    names_read: HashMap<u32, Arc<str>>,
}

impl BlocksAndValuesOfOneHelper {
    fn of_the_node(
        &mut self,
        board: &HelperProcessLossCountBoard,
        written: &HelperProcessBlockOrValueOfItsNode,
    ) -> FinishedBlockOrValueOfANode {
        let name = self
            .names_read
            .entry(written.name_number)
            .or_insert_with(|| {
                board
                    .name_of_a_block_or_value(written.name_number)
                    .map_or_else(|| OTHER_NAMES.into(), Arc::from)
            });
        FinishedBlockOrValueOfANode {
            row: self.row,
            process: ProcessOfANodesBlocks::Helper(self.number),
            name: Arc::clone(name),
            finished: FinishedBlockOrValue::as_a_helper_wrote_it(written),
        }
    }

    /// A block the helper, which ended at `helper_ended_at_ns`, never finished.
    fn it_died_in(
        &mut self,
        board: &HelperProcessLossCountBoard,
        written: &HelperProcessBlockOrValueOfItsNode,
        helper_ended_at_ns: u64,
    ) -> FinishedBlockOrValueOfANode {
        let mut block = self.of_the_node(board, written);
        if let BlockOrValue::Block {
            elapsed_ns, ended, ..
        } = &mut block.finished.what
        {
            *elapsed_ns = helper_ended_at_ns.saturating_sub(written.at_monotonic_ns);
            *ended = HowABlockEnded::ItsProcessDied;
        }
        block
    }
}

#[derive(Default)]
struct HelpersOfAProject {
    boards: Vec<HelperBoardOfARow>,
    helpers_so_far: u32,
}

/// The runs, blocks and values of a project's nodes that each run in a process of their own, read
/// off the boards those processes write them on.
#[derive(Default)]
pub(super) struct WorkReadOffHelperBoards {
    helpers: Mutex<HelpersOfAProject>,
}

impl std::fmt::Debug for WorkReadOffHelperBoards {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkReadOffHelperBoards")
            .field("helpers", &self.helpers.lock().boards.len())
            .finish()
    }
}

impl WorkReadOffHelperBoards {
    /// Take what the node of `row` finishes off `board` from now on, holding it when
    /// `a_recording_is_under_way`.
    pub(super) fn take_the_work_of_a_row_off(
        &self,
        row: RowOfANodeInRecordings,
        board: &Arc<HelperProcessLossCountBoard>,
        a_recording_is_under_way: &AtomicBool,
    ) {
        let mut helpers = self.helpers.lock();
        let number = helpers.helpers_so_far;
        helpers.helpers_so_far += 1;
        helpers
            .boards
            .retain(|helper| helper.board.strong_count() > 0);
        helpers.boards.push(HelperBoardOfARow {
            row,
            board: Arc::downgrade(board),
            // Read under the lock: a recording that starts meanwhile holds this board itself.
            held_for_the_recording: a_recording_is_under_way
                .load(Ordering::Relaxed)
                .then(|| Arc::clone(board)),
            runs_taken: 0,
            runs_taken_for_lately: 0,
            blocks_and_values_taken: 0,
            blocks_and_values_left_out: 0,
            messages_taken: 0,
            messages_of_runs_to_come: BTreeMap::new(),
            blocks_and_values_named: BlocksAndValuesOfOneHelper {
                row,
                number,
                names_read: HashMap::new(),
            },
        });
    }

    /// Hold every helper's board for a recording that begins now, passing over the runs an earlier
    /// one left on it, and set `a_recording_is_under_way`.
    pub(super) fn hold_every_board_as_a_recording_begins(
        &self,
        a_recording_is_under_way: &AtomicBool,
    ) {
        let mut helpers = self.helpers.lock();
        for helper in helpers.boards.iter_mut() {
            helper.held_for_the_recording = helper.board.upgrade();
            if let Some(board) = &helper.held_for_the_recording {
                helper.runs_taken = board.finished_node_runs_written();
                helper.blocks_and_values_taken = board.blocks_and_values_written();
                helper.blocks_and_values_left_out = board.blocks_and_values_left_out();
                helper.messages_taken = board.messages_written();
                helper.messages_of_runs_to_come.clear();
            }
        }
        // Once each board's place is noted, so no run a helper writes on being told is passed
        // over, and under the lock, so a board added meanwhile is held.
        a_recording_is_under_way.store(true, Ordering::Relaxed);
    }

    /// Hand `take` every run the helpers wrote since this last did, recorded or not.
    pub(super) fn take_the_runs_since_this_last_did(
        &self,
        mut take: impl FnMut(RowOfANodeInRecordings, MeasuredNodeRun),
    ) {
        for helper in self.helpers.lock().boards.iter_mut() {
            let Some(board) = helper.board.upgrade() else {
                continue;
            };
            board.take_the_finished_node_runs_after(
                &mut helper.runs_taken_for_lately,
                board.finished_node_runs_written(),
                |written| take(helper.row, MeasuredNodeRun::as_a_helper_wrote_it(&written)),
            );
        }
    }

    /// Let go of every board, the recording over.
    pub(super) fn let_go_of_every_board(&self) {
        let mut helpers = self.helpers.lock();
        for helper in helpers.boards.iter_mut() {
            helper.held_for_the_recording = None;
        }
        helpers
            .boards
            .retain(|helper| helper.board.strong_count() > 0);
    }

    /// Hand `take` every run, block, value and message the helpers wrote since this last did, and
    /// answer how many were lost, overwritten first or left out by the helper. The board of a helper
    /// that ended is let go of once its last are taken, among them the blocks it died in.
    pub(super) fn take_all_that_waits(
        &self,
        mut take: impl FnMut(RowOfANodeInRecordings, WhatAHelperWrote<'_>),
    ) -> u64 {
        let mut lost = 0;
        self.helpers.lock().boards.retain_mut(|helper| {
            let HelperBoardOfARow {
                row,
                held_for_the_recording: Some(board),
                runs_taken,
                blocks_and_values_taken,
                blocks_and_values_left_out,
                messages_taken,
                messages_of_runs_to_come,
                blocks_and_values_named,
                ..
            } = helper
            else {
                return true;
            };
            // Read first, so what is taken below is the last an ended helper wrote.
            let helper_ended_at_ns = board.its_helper_ended_at_ns().or_else(|| {
                (Arc::strong_count(board) == 1).then(|| MediaClock::now().as_nanos() as u64)
            });
            // Read before the messages, which a helper writes ahead of their run, so each run
            // taken below comes with all of its own.
            let runs_written = board.finished_node_runs_written();
            lost += board.take_the_messages_after(messages_taken, |written| {
                if written.its_run_began_at_monotonic_ns == 0 {
                    let marked = MarkedMessage::as_a_helper_wrote_it(&written);
                    take(*row, WhatAHelperWrote::MarkedMessage(marked));
                } else {
                    messages_of_runs_to_come
                        .entry(written.its_run_began_at_monotonic_ns)
                        .or_default()
                        .note_what_a_helper_wrote(&written);
                }
            });
            lost += board.take_the_finished_node_runs_after(runs_taken, runs_written, |written| {
                if written.its_project_was_recorded == 0 {
                    return;
                }
                // Those of earlier runs are of ones overwritten before they were taken.
                *messages_of_runs_to_come =
                    messages_of_runs_to_come.split_off(&written.began_at_monotonic_ns);
                let messages = messages_of_runs_to_come
                    .remove(&written.began_at_monotonic_ns)
                    .unwrap_or_default();
                take(*row, WhatAHelperWrote::Run(&written, messages));
            });
            lost += board.take_the_blocks_and_values_after(blocks_and_values_taken, |written| {
                take(
                    *row,
                    WhatAHelperWrote::BlockOrValue(
                        blocks_and_values_named.of_the_node(board, &written),
                    ),
                );
            });
            let left_out_before = std::mem::replace(
                blocks_and_values_left_out,
                board.blocks_and_values_left_out(),
            );
            lost += u64::from(blocks_and_values_left_out.saturating_sub(left_out_before));
            let Some(helper_ended_at_ns) = helper_ended_at_ns else {
                return true;
            };
            for written in board.blocks_under_way() {
                take(
                    *row,
                    WhatAHelperWrote::BlockOrValue(blocks_and_values_named.it_died_in(
                        board,
                        &written,
                        helper_ended_at_ns,
                    )),
                );
            }
            false
        });
        lost
    }
}
