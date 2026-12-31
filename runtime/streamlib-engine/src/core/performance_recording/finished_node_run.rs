// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::num::NonZeroU32;

use streamlib_ipc_types::{
    FINISHED_NODE_RUN_ON_A_CORE_NOT_KNOWN, FINISHED_NODE_RUN_ON_AN_INTERVAL_OF_ITS_OWN,
    FINISHED_NODE_RUN_ON_NO_TICK, FINISHED_NODE_RUN_ON_THE_PROJECTS_BEAT,
    FINISHED_NODE_RUN_ON_THE_PROJECTS_STEPS, HelperProcessFinishedNodeRun, RunOfANodeToCount,
};

use super::core_a_thread_is_on::{CoresOfARun, core_this_thread_is_on, number_of_this_thread};
use super::machine_clocks_a_recording_reads::processor_time_of_this_thread_ns;
use super::messages_of_a_node::{MessagesOfARun, gather_the_messages_of_a_run};
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use crate::core::execution::continuous_schedule::{
    TickOfARun, WhatTheTickCounts, tick_of_the_run_in_progress,
};
use crate::core::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;
use crate::core::media_clock::MediaClock;

/// What the index of a recorded run's tick counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum WhatARecordedTickCounts {
    /// Runs on an interval of the node's own.
    AnIntervalOfItsOwn,
    /// The project's beat.
    TheProjectsBeat,
    /// The project's steps, behind the step barrier.
    TheProjectsSteps,
}

impl WhatARecordedTickCounts {
    pub(super) fn as_a_helper_writes_it(self) -> u32 {
        match self {
            Self::AnIntervalOfItsOwn => FINISHED_NODE_RUN_ON_AN_INTERVAL_OF_ITS_OWN,
            Self::TheProjectsBeat => FINISHED_NODE_RUN_ON_THE_PROJECTS_BEAT,
            Self::TheProjectsSteps => FINISHED_NODE_RUN_ON_THE_PROJECTS_STEPS,
        }
    }

    pub(super) fn as_a_helper_wrote_it(written: u32) -> Option<Self> {
        match written {
            FINISHED_NODE_RUN_ON_AN_INTERVAL_OF_ITS_OWN => Some(Self::AnIntervalOfItsOwn),
            FINISHED_NODE_RUN_ON_THE_PROJECTS_BEAT => Some(Self::TheProjectsBeat),
            FINISHED_NODE_RUN_ON_THE_PROJECTS_STEPS => Some(Self::TheProjectsSteps),
            _ => None,
        }
    }
}

/// The tick a recorded run was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct TickOfARecordedRun {
    pub(super) index: i64,
    pub(super) counts: WhatARecordedTickCounts,
    /// Which of the ways the project's beat was driven as the run began.
    pub(super) beat_epoch: u64,
}

impl TickOfARecordedRun {
    /// The tick `index` of the beat `project_clock` drives.
    pub(super) fn of_the_beat_of(
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
        index: i64,
    ) -> Self {
        Self {
            index,
            counts: if project_clock.runs_behind_the_step_barrier() {
                WhatARecordedTickCounts::TheProjectsSteps
            } else {
                WhatARecordedTickCounts::TheProjectsBeat
            },
            beat_epoch: project_clock.beat_as_it_is_driven().epoch.0,
        }
    }

    pub(super) fn of_a_run_on(
        tick: TickOfARun,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) -> Self {
        let on_the_beat = Self::of_the_beat_of(project_clock, tick.index);
        match tick.counts {
            WhatTheTickCounts::AnIntervalOfItsOwn => Self {
                counts: WhatARecordedTickCounts::AnIntervalOfItsOwn,
                ..on_the_beat
            },
            WhatTheTickCounts::TheProjectsBeat
            | WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs
            | WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames
            | WhatTheTickCounts::TheProjectsBeatOnItsTimerReadUpToTheTick => on_the_beat,
        }
    }
}

/// The thread a run ran on, and the cores it was on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct WhereARunRan {
    /// The kernel's number of its thread, where another may see it by that.
    pub(super) thread: Option<NonZeroU32>,
    pub(super) cores: CoresOfARun,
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
    pub(super) ran_on: WhereARunRan,
    /// The ticks skipped just before it, which a recording tells by its ticks' own numbers.
    pub(super) ticks_skipped: u64,
}

/// Run `run`, one run of a node pacing on `project_clock`, handing it when it began, and answer what
/// it answered beside how it ran.
pub(crate) fn measure_when_a_node_ran<R>(
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    run: impl FnOnce(u64) -> R,
) -> (R, MeasuredNodeRun) {
    let on_tick = tick_of_the_run_in_progress();
    let ticks_skipped = on_tick.map_or(0, |tick| tick.ticks_skipped);
    let tick = on_tick.map(|tick| TickOfARecordedRun::of_a_run_on(tick, project_clock));
    let core_it_began_on = core_this_thread_is_on();
    let processor_time_before_ns = processor_time_of_this_thread_ns();
    let began_at_ns = MediaClock::now().as_nanos() as u64;
    let outcome = run(began_at_ns);
    let elapsed_ns = (MediaClock::now().as_nanos() as u64).saturating_sub(began_at_ns);
    let thread_processor_time_ns = processor_time_of_this_thread_ns()
        .zip(processor_time_before_ns)
        .map(|(after_ns, before_ns)| after_ns.saturating_sub(before_ns));
    let measured = MeasuredNodeRun {
        began_at_ns,
        elapsed_ns,
        thread_processor_time_ns,
        tick,
        ran_on: WhereARunRan {
            thread: number_of_this_thread(),
            cores: CoresOfARun {
                it_began_on: core_it_began_on,
                it_ended_on: core_this_thread_is_on(),
            },
        },
        ticks_skipped,
    };
    (outcome, measured)
}

/// [`measure_when_a_node_ran`], beside the messages the run sent and read.
pub(crate) fn measure_a_node_run<R>(
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    run: impl FnOnce() -> R,
) -> (R, MeasuredNodeRun, MessagesOfARun) {
    let ((outcome, messages), measured) = measure_when_a_node_ran(project_clock, |began_at_ns| {
        gather_the_messages_of_a_run(began_at_ns, run)
    });
    (outcome, measured, messages)
}

impl MeasuredNodeRun {
    /// A run of `elapsed_ns` that ended at `ended_at_ns`, past one tick, for a test.
    #[cfg(test)]
    pub(crate) fn that_ended_at(ended_at_ns: u64, elapsed_ns: u64) -> Self {
        Self {
            began_at_ns: ended_at_ns - elapsed_ns,
            elapsed_ns,
            thread_processor_time_ns: None,
            tick: None,
            ran_on: WhereARunRan::default(),
            ticks_skipped: 1,
        }
    }

    pub(crate) fn began_at_ns(&self) -> u64 {
        self.began_at_ns
    }

    pub(super) fn finished_at_ns(&self) -> u64 {
        self.began_at_ns.saturating_add(self.elapsed_ns)
    }

    /// The run as it is counted in its second, its thread having spent `processor_time_ns` since
    /// the one before.
    pub(crate) fn to_count(&self, processor_time_ns: Option<u64>) -> RunOfANodeToCount {
        RunOfANodeToCount {
            finished_at_monotonic_ns: self.finished_at_ns(),
            elapsed_ns: self.elapsed_ns,
            processor_time_ns,
            ticks_skipped: self.ticks_skipped,
        }
    }

    /// The processor time its thread spent in it, where the platform measures one run.
    #[cfg(not(windows))]
    pub(crate) fn thread_processor_time_ns(&self) -> Option<u64> {
        self.thread_processor_time_ns
    }

    /// The run as the helper that ran it writes it for its parent, its project recorded as it ran or
    /// not, as `its_project_was_recorded` says.
    pub(crate) fn as_a_helper_writes_it(
        &self,
        its_project_was_recorded: bool,
    ) -> HelperProcessFinishedNodeRun {
        HelperProcessFinishedNodeRun {
            began_at_monotonic_ns: self.began_at_ns,
            elapsed_ns: self.elapsed_ns,
            thread_processor_time_ns: self.thread_processor_time_ns.unwrap_or_default(),
            tick_index: self.tick.map_or(0, |tick| tick.index),
            beat_epoch: self.tick.map_or(0, |tick| tick.beat_epoch),
            what_its_tick_counts: self.tick.map_or(FINISHED_NODE_RUN_ON_NO_TICK, |tick| {
                tick.counts.as_a_helper_writes_it()
            }),
            its_thread_processor_time_was_measured: u16::from(
                self.thread_processor_time_ns.is_some(),
            ),
            its_project_was_recorded: u16::from(its_project_was_recorded),
            thread_number: self.ran_on.thread.map_or(0, NonZeroU32::get),
            core_it_began_on: as_a_helper_writes_a_core(self.ran_on.cores.it_began_on),
            core_it_ended_on: as_a_helper_writes_a_core(self.ran_on.cores.it_ended_on),
            reserved: 0,
        }
    }

    /// The run a helper wrote as `written`, on no tick when it names a kind of tick unknown here.
    pub(super) fn as_a_helper_wrote_it(written: &HelperProcessFinishedNodeRun) -> Self {
        Self {
            began_at_ns: written.began_at_monotonic_ns,
            elapsed_ns: written.elapsed_ns,
            thread_processor_time_ns: (written.its_thread_processor_time_was_measured != 0)
                .then_some(written.thread_processor_time_ns),
            tick: WhatARecordedTickCounts::as_a_helper_wrote_it(written.what_its_tick_counts).map(
                |counts| TickOfARecordedRun {
                    index: written.tick_index,
                    counts,
                    beat_epoch: written.beat_epoch,
                },
            ),
            ran_on: WhereARunRan {
                thread: NonZeroU32::new(written.thread_number),
                // The number that says none is past the most a core has.
                cores: CoresOfARun {
                    it_began_on: written.core_it_began_on.try_into().ok(),
                    it_ended_on: written.core_it_ended_on.try_into().ok(),
                },
            },
            ticks_skipped: 0,
        }
    }
}

fn as_a_helper_writes_a_core(core: Option<u16>) -> u32 {
    core.map_or(FINISHED_NODE_RUN_ON_A_CORE_NOT_KNOWN, u32::from)
}

/// One run of a node, recorded once it finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FinishedNodeRun {
    pub(super) row: RowOfANodeInRecordings,
    pub(super) measured: MeasuredNodeRun,
    pub(super) messages: MessagesOfARun,
}
