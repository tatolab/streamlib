// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What became of the messages of a helper's node, on its board. Those of a run are written before
//! the run is, so whoever finds the run finds them too.

use streamlib_ipc_types::HelperProcessMessageOfItsNode;

use super::{HelperProcessLossCountBoard, HelperProcessLossCountBoardWriter};

impl HelperProcessLossCountBoardWriter {
    /// Write `message` for the recording the helper's project is under.
    pub(crate) fn write_a_message_of_its_node(&self, message: HelperProcessMessageOfItsNode) {
        self.board_write_handles.messages.lock().write(message);
    }
}

impl HelperProcessLossCountBoard {
    /// How many messages of its node the helper has written so far.
    pub(crate) fn messages_written(&self) -> u64 {
        self.board_read_handles.messages.written()
    }

    /// Hand `take` every message of its node the helper wrote after the first `taken`, as
    /// [`Self::take_the_finished_node_runs_after`] does its runs.
    pub(crate) fn take_the_messages_after(
        &self,
        taken: &mut u64,
        take: impl FnMut(HelperProcessMessageOfItsNode),
    ) -> u64 {
        self.board_read_handles
            .messages
            .take_those_after(taken, take)
    }
}
