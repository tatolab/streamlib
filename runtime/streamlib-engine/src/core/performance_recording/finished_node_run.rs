// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::{AtomicU64, Ordering};

use crossbeam_queue::ArrayQueue;
use streamlib_ipc_types::{
    FINISHED_NODE_RUN_ON_AN_INTERVAL_OF_ITS_OWN, FINISHED_NODE_RUN_ON_NO_TICK,
    FINISHED_NODE_RUN_ON_THE_PROJECTS_BEAT, FINISHED_NODE_RUN_ON_THE_PROJECTS_STEPS,
    HelperProcessFinishedNodeRun,
};

use super::machine_clocks_a_recording_reads::processor_time_of_this_thread_ns;
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use crate::core::execution::continuous_schedule::{
    TickOfARun, WhatTheTickCounts, tick_of_the_run_in_progress,
};
use crate::core::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;
use crate::core::media_clock::MediaClock;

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
    pub(super) fn of_a_run_on(
        tick: TickOfARun,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) -> Self {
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

/// When one run of a node ran, for how long and for which tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MeasuredNodeRun {
    /// When it began, on the machine's monotonic clock.
    pub(super) began_at_ns: u64,
    pub(super) elapsed_ns: u64,
    /// The processor time its thread spent in it, where the platform measures one run.
    pub(super) thread_processor_time_ns: Option<u64>,
    /// The tick it was for, for a run that had one.
    pub(super) tick: Option<TickOfARecordedRun>,
}

/// Run `run`, one run of a node pacing on `project_clock`, and answer what it answered beside how
/// it ran.
pub(crate) fn measure_a_node_run<R>(
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    run: impl FnOnce() -> R,
) -> (R, MeasuredNodeRun) {
    let tick = tick_of_the_run_in_progress()
        .map(|tick| TickOfARecordedRun::of_a_run_on(tick, project_clock));
    let processor_time_before_ns = processor_time_of_this_thread_ns();
    let began_at_ns = MediaClock::now().as_nanos() as u64;
    let outcome = run();
    let elapsed_ns = (MediaClock::now().as_nanos() as u64).saturating_sub(began_at_ns);
    let thread_processor_time_ns = processor_time_of_this_thread_ns()
        .zip(processor_time_before_ns)
        .map(|(after_ns, before_ns)| after_ns.saturating_sub(before_ns));
    let measured = MeasuredNodeRun {
        began_at_ns,
        elapsed_ns,
        thread_processor_time_ns,
        tick,
    };
    (outcome, measured)
}

impl MeasuredNodeRun {
    /// The run as the helper that ran it writes it for its parent.
    pub(crate) fn as_a_helper_writes_it(&self) -> HelperProcessFinishedNodeRun {
        HelperProcessFinishedNodeRun {
            began_at_monotonic_ns: self.began_at_ns,
            elapsed_ns: self.elapsed_ns,
            thread_processor_time_ns: self.thread_processor_time_ns.unwrap_or_default(),
            tick_index: self.tick.map_or(0, |tick| tick.index),
            beat_epoch: self.tick.map_or(0, |tick| tick.beat_epoch),
            what_its_tick_counts: match self.tick.map(|tick| tick.counts) {
                None => FINISHED_NODE_RUN_ON_NO_TICK,
                Some(WhatARecordedTickCounts::AnIntervalOfItsOwn) => {
                    FINISHED_NODE_RUN_ON_AN_INTERVAL_OF_ITS_OWN
                }
                Some(WhatARecordedTickCounts::TheProjectsBeat) => {
                    FINISHED_NODE_RUN_ON_THE_PROJECTS_BEAT
                }
                Some(WhatARecordedTickCounts::TheProjectsSteps) => {
                    FINISHED_NODE_RUN_ON_THE_PROJECTS_STEPS
                }
            },
            its_thread_processor_time_was_measured: u32::from(
                self.thread_processor_time_ns.is_some(),
            ),
        }
    }

    /// The run a helper wrote as `written`, on no tick when it names a kind of tick unknown here.
    pub(super) fn as_a_helper_wrote_it(written: &HelperProcessFinishedNodeRun) -> Self {
        let tick_counts = match written.what_its_tick_counts {
            FINISHED_NODE_RUN_ON_AN_INTERVAL_OF_ITS_OWN => {
                Some(WhatARecordedTickCounts::AnIntervalOfItsOwn)
            }
            FINISHED_NODE_RUN_ON_THE_PROJECTS_BEAT => {
                Some(WhatARecordedTickCounts::TheProjectsBeat)
            }
            FINISHED_NODE_RUN_ON_THE_PROJECTS_STEPS => {
                Some(WhatARecordedTickCounts::TheProjectsSteps)
            }
            _ => None,
        };
        Self {
            began_at_ns: written.began_at_monotonic_ns,
            elapsed_ns: written.elapsed_ns,
            thread_processor_time_ns: (written.its_thread_processor_time_was_measured != 0)
                .then_some(written.thread_processor_time_ns),
            tick: tick_counts.map(|counts| TickOfARecordedRun {
                index: written.tick_index,
                counts,
                beat_epoch: written.beat_epoch,
            }),
        }
    }
}

/// One run of a node, recorded once it finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FinishedNodeRun {
    pub(super) row: RowOfANodeInRecordings,
    pub(super) measured: MeasuredNodeRun,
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
        if finished_node_run.measured.began_at_ns < self.recording_began_at_ns {
            return;
        }
        if self.finished_node_runs.push(finished_node_run).is_err() {
            self.count_lost(1);
        }
    }

    /// Count `runs` that were lost before they reached this.
    pub(super) fn count_lost(&self, runs: u64) {
        self.lost.fetch_add(runs, Ordering::Relaxed);
    }

    pub(super) fn take_the_oldest(&self) -> Option<FinishedNodeRun> {
        self.finished_node_runs.pop()
    }

    pub(super) fn lost(&self) -> u64 {
        self.lost.load(Ordering::Relaxed)
    }
}
