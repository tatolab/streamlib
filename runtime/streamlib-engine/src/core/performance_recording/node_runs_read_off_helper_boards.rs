// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::Mutex;
use streamlib_ipc_types::{HelperProcessBlockOrValueOfItsNode, HelperProcessFinishedNodeRun};

use super::blocks_and_values_of_a_node::{
    BlockOrValue, FinishedBlockOrValue, FinishedBlockOrValueOfANode, OTHER_NAMES,
    ProcessOfANodesBlocks,
};
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use crate::core::media_clock::MediaClock;
use crate::iceoryx2::HelperProcessLossCountBoard;

/// What a helper wrote on its board for the recording its project is under.
pub(super) enum WhatAHelperWrote<'written> {
    Run(&'written HelperProcessFinishedNodeRun),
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
    blocks_and_values_taken: u64,
    /// The helper's number among those of the project.
    number: u32,
    /// The names of its blocks and values read so far.
    names: HashMap<u32, Arc<str>>,
}

impl HelperBoardOfARow {
    fn block_or_value(
        &mut self,
        board: &HelperProcessLossCountBoard,
        written: &HelperProcessBlockOrValueOfItsNode,
    ) -> FinishedBlockOrValueOfANode {
        let name = self.names.entry(written.name_number).or_insert_with(|| {
            board
                .name_of_a_block_or_value(written.name_number)
                .map_or_else(|| OTHER_NAMES.into(), Arc::from)
        });
        FinishedBlockOrValueOfANode {
            row: self.row,
            process: ProcessOfANodesBlocks::Helper(self.number),
            name: Arc::clone(name),
            finished: FinishedBlockOrValue::as_a_helper_wrote_it(written),
            its_process_died_in_it: false,
        }
    }

    /// The blocks the helper, now gone, never finished, each as long as it was until now.
    fn blocks_it_died_in(
        &mut self,
        board: &HelperProcessLossCountBoard,
    ) -> Vec<FinishedBlockOrValueOfANode> {
        let now_ns = MediaClock::now().as_nanos() as u64;
        board
            .blocks_under_way()
            .map(|written| {
                let mut block = self.block_or_value(board, &written);
                block.its_process_died_in_it = true;
                if let BlockOrValue::Block { elapsed_ns, .. } = &mut block.finished.what {
                    *elapsed_ns = now_ns.saturating_sub(written.at_monotonic_ns);
                }
                block
            })
            .collect()
    }
}

/// The runs of a project's nodes that each run in a process of their own, read off the boards
/// those processes write them on.
#[derive(Default)]
pub(super) struct NodeRunsReadOffHelperBoards {
    board_of_each_helper: Mutex<Vec<HelperBoardOfARow>>,
    helpers_so_far: AtomicU32,
}

impl std::fmt::Debug for NodeRunsReadOffHelperBoards {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NodeRunsReadOffHelperBoards")
            .field("helpers", &self.board_of_each_helper.lock().len())
            .finish()
    }
}

impl NodeRunsReadOffHelperBoards {
    /// Take the runs of the node of `row` off `board` from now on, holding it when
    /// `a_recording_is_under_way`.
    pub(super) fn take_the_runs_of_a_row_off(
        &self,
        row: RowOfANodeInRecordings,
        board: &Arc<HelperProcessLossCountBoard>,
        a_recording_is_under_way: &AtomicBool,
    ) {
        let mut board_of_each_helper = self.board_of_each_helper.lock();
        board_of_each_helper.retain(|helper| helper.board.strong_count() > 0);
        board_of_each_helper.push(HelperBoardOfARow {
            row,
            board: Arc::downgrade(board),
            // Read under the lock: a recording that starts meanwhile holds this board itself.
            held_for_the_recording: a_recording_is_under_way
                .load(Ordering::Relaxed)
                .then(|| Arc::clone(board)),
            runs_taken: 0,
            blocks_and_values_taken: 0,
            number: self.helpers_so_far.fetch_add(1, Ordering::Relaxed),
            names: HashMap::new(),
        });
    }

    /// Hold every helper's board for a recording that begins now, passing over the runs an earlier
    /// one left on it, and set `a_recording_is_under_way`.
    pub(super) fn hold_every_board_as_a_recording_begins(
        &self,
        a_recording_is_under_way: &AtomicBool,
    ) {
        let mut board_of_each_helper = self.board_of_each_helper.lock();
        for helper in board_of_each_helper.iter_mut() {
            helper.held_for_the_recording = helper.board.upgrade();
            if let Some(board) = &helper.held_for_the_recording {
                helper.runs_taken = board.finished_node_runs_written();
                helper.blocks_and_values_taken = board.blocks_and_values_written();
            }
        }
        // Once each board's place is noted, so no run a helper writes on being told is passed
        // over, and under the lock, so a board added meanwhile is held.
        a_recording_is_under_way.store(true, Ordering::Relaxed);
    }

    /// Let go of every board, the recording over.
    pub(super) fn let_go_of_every_board(&self) {
        let mut board_of_each_helper = self.board_of_each_helper.lock();
        for helper in board_of_each_helper.iter_mut() {
            helper.held_for_the_recording = None;
        }
        board_of_each_helper.retain(|helper| helper.board.strong_count() > 0);
    }

    /// Hand `take` every run, block and value the helpers wrote since this last did, and answer how
    /// many were overwritten first. A board no one else holds is let go of once its last are taken,
    /// among them the blocks its helper died in.
    pub(super) fn take_all_that_waits(
        &self,
        mut take: impl FnMut(RowOfANodeInRecordings, WhatAHelperWrote<'_>),
    ) -> u64 {
        let mut overwritten = 0;
        self.board_of_each_helper.lock().retain_mut(|helper| {
            let Some(board) = helper.held_for_the_recording.take() else {
                return true;
            };
            let its_helper_is_gone = Arc::strong_count(&board) == 1;
            let row = helper.row;
            overwritten +=
                board.take_the_finished_node_runs_after(&mut helper.runs_taken, |written| {
                    take(row, WhatAHelperWrote::Run(&written));
                });
            let mut blocks_and_values_taken = helper.blocks_and_values_taken;
            overwritten +=
                board.take_the_blocks_and_values_after(&mut blocks_and_values_taken, |written| {
                    let written = helper.block_or_value(&board, &written);
                    take(row, WhatAHelperWrote::BlockOrValue(written));
                });
            helper.blocks_and_values_taken = blocks_and_values_taken;
            if its_helper_is_gone {
                for block in helper.blocks_it_died_in(&board) {
                    take(row, WhatAHelperWrote::BlockOrValue(block));
                }
            }
            helper.held_for_the_recording = Some(board);
            !its_helper_is_gone
        });
        overwritten
    }
}
