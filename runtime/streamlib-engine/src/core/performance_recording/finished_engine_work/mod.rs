// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use super::finished_node_run::TickOfARecordedRun;
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use super::requests_to_the_engine::HandledRequest;
use super::shader_builds_under_way::ShaderBuildOfARecording;
use crate::core::media_clock::MediaClock;

/// A thread of this process as the operating system tells it from the others that run, which gives
/// one that ended to a later one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct ThreadOfThisProcess(u64);

impl ThreadOfThisProcess {
    /// This thread, asked of the operating system: a thread local of a library loaded while the
    /// process runs is allocated as each thread first touches it.
    pub(super) fn this_one() -> Self {
        #[cfg(unix)]
        // SAFETY: takes nothing and always answers.
        let thread = unsafe { libc::pthread_self() } as u64;
        #[cfg(windows)]
        // SAFETY: takes nothing and always answers.
        let thread =
            u64::from(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() });
        Self(thread)
    }

    /// Its number, which is never zero.
    pub(super) fn number(self) -> u64 {
        self.0
    }
}

/// What the engine did for a run of a node, apart from the passes the graphics card ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EngineWork {
    /// A thread blocked until the graphics card finished something.
    WaitOnTheGraphicsCard,
    /// A shader compiled, or a pipeline of them made.
    ShaderBuild(ShaderBuildOfARecording),
    /// Work handed to the graphics card.
    Submission {
        /// The device's number of it.
        number: u64,
        /// What its work is.
        named: String,
    },
    /// A request the node made from a process of its own.
    RequestHandled(HandledRequest),
    /// A thread blocked until another let go of the lock of this name.
    WaitForALock(&'static str),
    /// How many of the node's frames the graphics card had once its latest was handed over.
    FramesInFlight(u32),
}

/// A piece of the engine's work for a run, once it finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FinishedEngineWork {
    pub(super) row: RowOfANodeInRecordings,
    /// The tick of the run it was for, for a run that had one.
    pub(super) tick: Option<TickOfARecordedRun>,
    pub(super) work: EngineWork,
    pub(super) thread: ThreadOfThisProcess,
    /// On the machine's monotonic clock.
    pub(super) began_at_ns: u64,
    pub(super) elapsed_ns: u64,
}

impl FinishedEngineWork {
    /// `work` this thread did for a run of the node of `row` in the last `elapsed`.
    pub(super) fn finished_now(
        row: RowOfANodeInRecordings,
        tick: Option<TickOfARecordedRun>,
        work: EngineWork,
        elapsed: Duration,
    ) -> Self {
        Self {
            row,
            tick,
            work,
            thread: ThreadOfThisProcess::this_one(),
            began_at_ns: MediaClock::now().saturating_sub(elapsed).as_nanos() as u64,
            elapsed_ns: elapsed.as_nanos() as u64,
        }
    }
}

#[cfg(test)]
mod tests;
