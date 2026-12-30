// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::Mutex;
use streamlib_ipc_types::HelperProcessFinishedNodeRun;

use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use crate::iceoryx2::HelperProcessLossCountBoard;

/// The board one helper writes its node's runs on, and how far they were taken off it.
struct HelperBoardOfARow {
    row: RowOfANodeInRecordings,
    board: Weak<HelperProcessLossCountBoard>,
    /// The board while the project is recorded, so one whose helper died or was replaced is there
    /// until its last runs are taken.
    held_for_the_recording: Option<Arc<HelperProcessLossCountBoard>>,
    runs_taken: u64,
}

/// The runs of a project's nodes that each run in a process of their own, read off the boards
/// those processes write them on.
#[derive(Default)]
pub(super) struct NodeRunsReadOffHelperBoards {
    board_of_each_helper: Mutex<Vec<HelperBoardOfARow>>,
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

    /// Hand `take` every run the helpers wrote since this last did, and answer how many were
    /// overwritten first. A board no one else holds is let go of once its last runs are taken.
    pub(super) fn take_every_run_waiting(
        &self,
        mut take: impl FnMut(RowOfANodeInRecordings, &HelperProcessFinishedNodeRun),
    ) -> u64 {
        let mut overwritten = 0;
        self.board_of_each_helper.lock().retain_mut(|helper| {
            let Some(board) = &helper.held_for_the_recording else {
                return true;
            };
            let its_helper_is_gone = Arc::strong_count(board) == 1;
            let row = helper.row;
            overwritten += board
                .take_the_finished_node_runs_after(&mut helper.runs_taken, |written| {
                    take(row, &written)
                });
            !its_helper_is_gone
        });
        overwritten
    }
}
