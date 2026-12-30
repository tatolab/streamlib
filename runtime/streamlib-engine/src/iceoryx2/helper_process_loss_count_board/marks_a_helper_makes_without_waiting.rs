// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks and values a helper's native code marks from threads that may not wait, taken to the
//! helper's board by a thread of its own.

use std::num::NonZeroU64;
use std::sync::{Arc, Weak};
use std::time::Duration;

use super::HelperProcessLossCountBoardWriter;
use crate::core::error::{Error, Result};
use crate::core::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;
use crate::core::performance_recording::MarksMadeWithoutWaiting;

/// How long marks gather between two takes while they keep coming.
const BETWEEN_TWO_TAKES_OF_MARKS: Duration = Duration::from_millis(5);

impl HelperProcessLossCountBoardWriter {
    /// Make room for the marks [`Self::begin_a_block_without_waiting`] and the calls beside it make,
    /// and start the thread that takes them to this board, for a node pacing on `project_clock`.
    /// The room made first is kept.
    pub fn take_marks_made_without_waiting(
        self: &Arc<Self>,
        project_clock: impl ClockANodeSchedulingLoopPacesOn + Send + 'static,
    ) -> Result<()> {
        let marks = Arc::new(MarksMadeWithoutWaiting::default());
        if self
            .marks_made_without_waiting
            .set(Arc::clone(&marks))
            .is_err()
        {
            return Ok(());
        }
        let board = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("marks-to-board".to_string())
            .spawn(move || take_marks_until_the_board_is_gone(&marks, &board, &project_clock))
            .map_err(|refusal| {
                Error::Runtime(format!(
                    "the thread that takes a node's native marks to its board: {refusal}"
                ))
            })?;
        Ok(())
    }

    /// Begin the block `name`, in UTF-8, of the node's own code on this thread, which neither locks,
    /// allocates nor waits; `None` where there is no room for it.
    pub fn begin_a_block_without_waiting(
        &self,
        name: &[u8],
        its_project_is_recorded: bool,
    ) -> Option<NonZeroU64> {
        self.marks_made_without_waiting
            .get()?
            .begin_a_block(name, its_project_is_recorded)
    }

    /// Finish `block`, once, as [`Self::begin_a_block_without_waiting`] began it.
    pub fn finish_a_block_without_waiting(&self, block: NonZeroU64, raised: bool) {
        if let Some(marks) = self.marks_made_without_waiting.get() {
            marks.finish_a_block(block, raised);
        }
    }

    /// [`Self::write_a_value_of_its_node`] as [`Self::begin_a_block_without_waiting`] begins a block.
    pub fn write_a_value_without_waiting(&self, name: &[u8], value: f64) {
        if let Some(marks) = self.marks_made_without_waiting.get() {
            marks.report_a_value(name, value);
        }
    }

    /// Take the marks made so far to the board, answering whether there were any: called before a
    /// block begins or finishes any other way, so one marked inside it on its thread is drawn there.
    pub(super) fn take_the_marks_waiting(
        &self,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) -> bool {
        self.marks_made_without_waiting.get().is_some_and(|marks| {
            marks.take_those_waiting(
                self.blocks_and_values_of_its_node(),
                project_clock,
                self.blocks_and_values_write_handles(),
                |name, elapsed_ms| self.note_the_time_of_a_block(name, elapsed_ms),
            )
        })
    }
}

impl Drop for HelperProcessLossCountBoardWriter {
    fn drop(&mut self) {
        if let Some(marks) = self.marks_made_without_waiting.get() {
            marks.wake_the_thread_that_takes_them();
        }
    }
}

fn take_marks_until_the_board_is_gone(
    marks: &MarksMadeWithoutWaiting,
    board: &Weak<HelperProcessLossCountBoardWriter>,
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
) {
    marks.wake_this_thread_for_marks();
    let mut said_some_were_left_out = false;
    while let Some(board) = board.upgrade() {
        let taken_any = board.take_the_marks_waiting(project_clock);
        drop(board);
        if marks.take_how_many_were_left_out() > 0 && !said_some_were_left_out {
            said_some_were_left_out = true;
            tracing::warn!(
                "a node's native code marked blocks and values faster than they are recorded, or \
                 never finished some, so some are missing from its recording"
            );
        }
        if taken_any {
            std::thread::sleep(BETWEEN_TWO_TAKES_OF_MARKS);
        } else {
            marks.park_until_a_mark_is_made();
        }
    }
}
