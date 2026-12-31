// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How often a node's audio device lost sound of its own accord, told among the node's values.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use streamlib::sdk::context::DeviceStreamLivenessReport;

use super::HelperProcessLossCountBoardWriter;
use crate::python_helper_project_clock::this_helpers_project_is_recorded;

#[cfg(test)]
mod tests;

const TIMES_THE_DEVICE_LOST_SOUND: &[u8] = b"times the device lost sound";

/// No count is this high, so the first one told is told even at zero.
const NOTHING_TOLD_YET: u64 = u64::MAX;

/// One stream's count, told from its device's thread as it changes.
pub(super) struct SoundLostByADevice {
    liveness_report: DeviceStreamLivenessReport,
    loss_count_board_writer: Option<Arc<HelperProcessLossCountBoardWriter>>,
    last_told: AtomicU64,
}

impl SoundLostByADevice {
    pub(super) fn of(
        liveness_report: DeviceStreamLivenessReport,
        loss_count_board_writer: Option<Arc<HelperProcessLossCountBoardWriter>>,
    ) -> Self {
        Self {
            liveness_report,
            loss_count_board_writer,
            last_told: AtomicU64::new(NOTHING_TOLD_YET),
        }
    }

    /// Tell the count if it changed, and nothing where the backend keeps none. Neither locks,
    /// allocates nor waits.
    pub(super) fn tell_a_new_count(&self) {
        if let Some(board) = &self.loss_count_board_writer
            && let Some(times) = self.a_new_count()
        {
            board.write_a_value_without_waiting(
                TIMES_THE_DEVICE_LOST_SOUND,
                times as f64,
                this_helpers_project_is_recorded(),
            );
        }
    }

    /// The count, where it is not the one answered last.
    fn a_new_count(&self) -> Option<u64> {
        let times = self.liveness_report.times_the_device_lost_sound()?;
        (self.last_told.swap(times, Ordering::Relaxed) != times).then_some(times)
    }
}
