// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_ipc_types::RunsOfANodeBySecondBoardEntry;

use crate::core::performance_recording::MeasuredNodeRun;

/// The runs of a node in each of the last seconds, as the process running it counts them.
#[derive(Default)]
pub(crate) struct RunsOfANodeCountedBySecond {
    by_second: RunsOfANodeBySecondBoardEntry,
    /// The processor time its thread was counted as of the last run.
    #[cfg(windows)]
    its_thread_was_counted_ns: Option<u64>,
}

impl RunsOfANodeCountedBySecond {
    /// Count a run that just finished on this thread.
    pub(crate) fn count(&mut self, ran: &MeasuredNodeRun) {
        let processor_time_ns = self.processor_time_to_count_ns(ran);
        self.by_second.count(&ran.to_count(processor_time_ns));
    }

    #[cfg(not(windows))]
    fn processor_time_to_count_ns(&self, ran: &MeasuredNodeRun) -> Option<u64> {
        ran.thread_processor_time_ns()
    }

    /// What the thread was counted since the run before: too coarse for a run, and right once a
    /// second of them is added up.
    #[cfg(windows)]
    fn processor_time_to_count_ns(&mut self, _ran: &MeasuredNodeRun) -> Option<u64> {
        let now_ns =
            crate::core::performance_recording::processor_time_this_thread_was_counted_ns()?;
        let before_ns = self.its_thread_was_counted_ns.replace(now_ns)?;
        Some(now_ns.saturating_sub(before_ns))
    }

    pub(crate) fn by_second(&self) -> RunsOfANodeBySecondBoardEntry {
        self.by_second
    }
}
