// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks and values a helper's native code marks from threads that may not wait, taken to the
//! helper's board by a thread of its own.

use std::num::NonZeroU64;
use std::sync::{Arc, Weak};
use std::time::Duration;

use super::HelperProcessLossCountBoardWriter;
use crate::core::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;
use crate::core::performance_recording::MarksMadeWithoutWaiting;

/// How long marks gather between two takes while they keep coming.
const BETWEEN_TWO_TAKES_OF_MARKS: Duration = Duration::from_millis(5);

impl HelperProcessLossCountBoardWriter {
    /// Start the thread that takes to this board the marks [`Self::begin_a_block_without_waiting`]
    /// and the calls beside it make, unless it was started before, for a node pacing on
    /// `project_clock`. Where the machine refuses the thread, a warning says that the marks are
    /// missing: a node runs without them.
    ///
    /// The marks of a helper's last few milliseconds are lost where it ends before they are taken.
    pub fn start_taking_the_marks_made_without_waiting(
        self: &Arc<Self>,
        project_clock: impl ClockANodeSchedulingLoopPacesOn + Send + 'static,
    ) {
        self.marks_made_without_waiting.get_or_init(|| {
            let marks = Arc::new(MarksMadeWithoutWaiting::default());
            let (taken_from, board) = (Arc::clone(&marks), Arc::downgrade(self));
            std::thread::Builder::new()
                .name("marks-to-board".to_string())
                .spawn(move || {
                    take_marks_until_the_board_is_gone(&taken_from, &board, &project_clock);
                })
                .inspect_err(|refusal| {
                    tracing::warn!(
                        "the blocks and values a node's native code marks are missing from its \
                         recordings, since the thread that takes them did not start: {refusal}"
                    );
                })
                .ok()
                .map(|_| marks)
        });
    }

    pub(super) fn marks_made_without_waiting(&self) -> Option<&MarksMadeWithoutWaiting> {
        self.marks_made_without_waiting.get()?.as_deref()
    }

    /// Begin the block `name`, in UTF-8, of the node's own code on this thread, which neither locks,
    /// allocates nor waits; `None` where there is no room for it.
    pub fn begin_a_block_without_waiting(
        &self,
        name: &[u8],
        its_project_is_recorded: bool,
    ) -> Option<NonZeroU64> {
        self.marks_made_without_waiting()?
            .begin_a_block(name, its_project_is_recorded)
    }

    /// Finish `block`, which [`Self::begin_a_block_without_waiting`] began, as it began it. A block
    /// is finished once: finishing it again may cost another block its end.
    pub fn finish_a_block_without_waiting(
        &self,
        block: NonZeroU64,
        raised: bool,
        its_project_is_recorded: bool,
    ) {
        if let Some(marks) = self.marks_made_without_waiting() {
            marks.finish_a_block(block, raised, its_project_is_recorded);
        }
    }

    /// [`Self::write_a_value_of_its_node`] as [`Self::begin_a_block_without_waiting`] begins a block.
    pub fn write_a_value_without_waiting(
        &self,
        name: &[u8],
        value: f64,
        its_project_is_recorded: bool,
    ) {
        if let Some(marks) = self.marks_made_without_waiting() {
            marks.report_a_value(name, value, its_project_is_recorded);
        }
    }

    /// Take the marks made so far to the board, answering whether there were any: called before a
    /// block begins or finishes any other way, so one marked inside it on its thread is drawn there.
    pub(super) fn take_the_marks_waiting(
        &self,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) -> bool {
        self.marks_made_without_waiting().is_some_and(|marks| {
            marks.take_those_waiting(
                self.blocks_and_values_of_its_node(),
                project_clock,
                self.blocks_and_values_write_handles(),
            )
        })
    }
}

impl Drop for HelperProcessLossCountBoardWriter {
    fn drop(&mut self) {
        if let Some(marks) = self.marks_made_without_waiting() {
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
        let left_out = marks.take_how_many_were_left_out();
        if left_out > 0 {
            board
                .blocks_and_values_write_handles()
                .count_those_left_out(left_out);
        }
        drop(board);
        if left_out > 0 && !said_some_were_left_out {
            said_some_were_left_out = true;
            tracing::warn!(
                "a node's native code marked blocks and values faster than they are recorded, or \
                 never finished some, so some are missing from its recording"
            );
        }
        if taken_any || left_out > 0 {
            std::thread::sleep(BETWEEN_TWO_TAKES_OF_MARKS);
        } else {
            marks.park_until_a_mark_is_made();
        }
    }
}
