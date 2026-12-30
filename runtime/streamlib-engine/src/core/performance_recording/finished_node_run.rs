// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::{AtomicU64, Ordering};

use crossbeam_queue::ArrayQueue;

use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use crate::core::context::ProjectClock;
use crate::core::execution::continuous_schedule::{TickOfARun, WhatTheTickCounts};

/// What the index of a recorded run's tick counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WhatARecordedTickCounts {
    /// Runs on an interval of the node's own.
    AnIntervalOfItsOwn,
    /// The project's beat.
    TheProjectsBeat,
    /// The project's steps, behind the step barrier.
    TheProjectsSteps,
}

/// The tick a recorded run was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TickOfARecordedRun {
    pub(super) index: i64,
    pub(super) counts: WhatARecordedTickCounts,
    /// Which of the ways the project's beat was driven as the run began.
    pub(super) beat_epoch: u64,
}

impl TickOfARecordedRun {
    pub(super) fn of_a_run_on(tick: TickOfARun, project_clock: &ProjectClock) -> Self {
        Self {
            index: tick.index,
            counts: match tick.counts {
                WhatTheTickCounts::AnIntervalOfItsOwn => {
                    WhatARecordedTickCounts::AnIntervalOfItsOwn
                }
                WhatTheTickCounts::TheProjectsBeat
                | WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs
                | WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames
                | WhatTheTickCounts::TheProjectsBeatOnItsTimerReadUpToTheTick => {
                    if project_clock.runs_behind_the_step_barrier() {
                        WhatARecordedTickCounts::TheProjectsSteps
                    } else {
                        WhatARecordedTickCounts::TheProjectsBeat
                    }
                }
            },
            beat_epoch: project_clock.beat_as_it_is_driven().epoch.0,
        }
    }
}

/// One run of a node, recorded once it finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FinishedNodeRun {
    pub(super) row: RowOfANodeInRecordings,
    /// When it began, on the machine's monotonic clock.
    pub(super) began_at_ns: u64,
    pub(super) elapsed_ns: u64,
    /// The processor time its thread spent in it, where the platform measures one run.
    pub(super) thread_processor_time_ns: Option<u64>,
    /// The tick it was for, for a run that had one.
    pub(super) tick: Option<TickOfARecordedRun>,
}

/// The finished runs of a recording under way that its thread has not written yet.
#[derive(Debug)]
pub(super) struct FinishedNodeRunsAwaitingTheirFile {
    /// When the recording began, on the machine's monotonic clock.
    recording_began_at_ns: u64,
    finished_node_runs: ArrayQueue<FinishedNodeRun>,
    lost: AtomicU64,
}

impl FinishedNodeRunsAwaitingTheirFile {
    /// The most held for a recording's thread to take: over a second of the runs of a project of
    /// 500 nodes at 60 a second.
    pub(super) const MOST_HELD: usize = 32 * 1024;

    pub(super) fn of_a_recording_begun_at(recording_began_at_ns: u64) -> Self {
        Self::holding_at_most(Self::MOST_HELD, recording_began_at_ns)
    }

    pub(super) fn holding_at_most(most_held: usize, recording_began_at_ns: u64) -> Self {
        Self {
            recording_began_at_ns,
            finished_node_runs: ArrayQueue::new(most_held),
            lost: AtomicU64::new(0),
        }
    }

    /// Hold `finished_node_run` for the recording's thread, or count it lost when that is behind.
    /// A run that began before the recording is no run of it.
    pub(super) fn hold_a_run_of_the_recording(&self, finished_node_run: FinishedNodeRun) {
        if finished_node_run.began_at_ns < self.recording_began_at_ns {
            return;
        }
        if self.finished_node_runs.push(finished_node_run).is_err() {
            self.lost.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn take_the_oldest(&self) -> Option<FinishedNodeRun> {
        self.finished_node_runs.pop()
    }

    pub(super) fn lost(&self) -> u64 {
        self.lost.load(Ordering::Relaxed)
    }
}
