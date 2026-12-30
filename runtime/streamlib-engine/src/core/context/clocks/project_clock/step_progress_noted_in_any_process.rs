// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use super::ProjectClock;

impl ProjectClock {
    /// Wake the step coordinator: a node's callback started or finished, or it
    /// finished a step.
    pub fn note_step_progress(&self) {
        self.step_progress_notes.note();
        if let Some(board) = &self.board_read_by_helpers {
            board
                .step_progress_wait()
                .wake_the_coordinator_if_it_waits();
        }
    }

    /// How many step-progress notes there have been, once there are more than
    /// `notes_seen`, a helper noted progress on its own board, or `longest_wait`
    /// passed.
    pub fn wait_for_step_progress_after(&self, notes_seen: u64, longest_wait: Duration) -> u64 {
        let Some(board) = &self.board_read_by_helpers else {
            return self
                .step_progress_notes
                .wait_for_a_note_after(notes_seen, longest_wait);
        };
        board
            .step_progress_wait()
            .wait_for_a_wake(longest_wait, || {
                self.step_progress_notes.notes() <= notes_seen
            });
        self.step_progress_notes.notes()
    }
}
