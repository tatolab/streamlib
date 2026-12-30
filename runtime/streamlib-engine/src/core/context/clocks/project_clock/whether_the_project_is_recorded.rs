// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::ProjectClock;

impl ProjectClock {
    /// Tell every helper reading this clock's board whether the project is recorded.
    pub(crate) fn tell_its_helpers_whether_the_project_is_recorded(&self, it_is_recorded: bool) {
        if let Some(board) = &self.board_read_by_helpers {
            board.publish_whether_the_project_is_recorded(it_is_recorded);
        }
    }
}
