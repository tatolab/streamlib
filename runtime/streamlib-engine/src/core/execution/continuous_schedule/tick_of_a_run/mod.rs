// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The tick a continuous node's run, or the run of a reactive node that follows
//! the beat, is for, which the node reads while the run lasts: the same values
//! for every node on the same tick, so motion moves by the tick's exact time
//! rather than by when a node read the clock.

use std::cell::Cell;

use streamlib_ipc_types::BeatTickAMessageWasWrittenOn;

use crate::core::context::{FramesOfABeatSource, ProjectBeatAsItIsDriven, ProjectBeatTick};

#[cfg(test)]
mod tests;

/// The tick one run of a continuous node is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickOfARun {
    /// Which tick: the beat's tick index on the project's beat, the step's
    /// index behind the step barrier, or the run's count on an interval of the
    /// node's own.
    pub index: i64,
    /// The pace time the run was due at, in nanoseconds: the tick's exact
    /// time, not when the run began. It goes on while project time is held.
    pub pace_ns: i64,
    /// Nanoseconds of pace time since the node's previous run was due, so skipped
    /// ticks are included; one period of its pace for its first run.
    pub dt_ns: i64,
    /// Ticks of the project's beat skipped just before this run, because the
    /// run before it went past them.
    pub ticks_skipped: u64,
    /// What `index` counts, which decides whether what the run writes carries
    /// it and how the run's `newest` reads take their messages.
    pub counts: WhatTheTickCounts,
}

/// What the index of a run's tick counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhatTheTickCounts {
    /// Runs on an interval of the node's own: what the run writes carries no
    /// tick of the project's beat.
    AnIntervalOfItsOwn,
    /// The project's beat, or its steps behind the step barrier, which the
    /// node runs on itself: what the run writes carries the tick.
    TheProjectsBeat,
    /// The project's beat, or its steps, as a reactive node follows it from
    /// what its inputs brought: what the run writes carries the tick, and its
    /// `newest` reads take no message written on a later tick.
    TheProjectsBeatFollowedFromItsInputs,
    /// The project's beat while the frames of its source drive it, which the
    /// node runs on itself as each tick is published: what the run writes
    /// carries the tick, and its `newest` reads take no message written on a
    /// later tick, so a run that starts late never takes the next frame.
    TheProjectsBeatDrivenByDeviceFrames,
    /// The project's beat on its timer, which the node runs on itself, while its clock names a
    /// source whose frames may drive it, or function nodes feed the node on each tick: what the
    /// run writes carries the tick, and its `newest` reads take no message written on a later
    /// tick, so a run on the timer still in progress as the source's first frame is written
    /// never takes that frame, nor one that starts late a value of the next tick.
    TheProjectsBeatOnItsTimerReadUpToTheTick,
}

/// How a run's `dt` is counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HowDtIsCounted {
    /// The pace time between the run's tick and the previous run's.
    ByPaceTime,
    /// The beat's period times the ticks between the run's and the previous
    /// run's, whatever their pace times: on a device's frames, whose captures jitter.
    ByTheBeatsPeriodPerTick,
}

impl HowDtIsCounted {
    /// How a run's `dt` is counted on the beat as `driven` drives it: by the
    /// beat's period per tick on a device's frames, by pace time on its timer
    /// and on a presenter's pictures, which come at the display's rate and not
    /// the beat's.
    pub fn on_the_beat_as_it_is_driven(driven: &ProjectBeatAsItIsDriven) -> Self {
        match driven.frames_driving_it() {
            Some(FramesOfABeatSource::CapturedByADevice) => Self::ByTheBeatsPeriodPerTick,
            Some(FramesOfABeatSource::ShownByAPresenter) | None => Self::ByPaceTime,
        }
    }
}

/// The ticks a node's runs are for, each with the time since the one before.
#[derive(Debug, Clone, Copy)]
pub struct TicksOfANodesRuns {
    period_ns: i64,
    previous_pace_ns: Option<i64>,
    previous_index: Option<i64>,
    counts: WhatTheTickCounts,
    dt_is_counted: HowDtIsCounted,
}

impl TicksOfANodesRuns {
    /// Ticks of runs on an interval of the node's own, `period_ns` long.
    pub fn with_a_period_of(period_ns: i64) -> Self {
        Self::counting(WhatTheTickCounts::AnIntervalOfItsOwn, period_ns)
    }

    /// Ticks of runs on the project's beat, or on its steps, `period_ns` apart.
    pub fn on_the_projects_beat_with_a_period_of(period_ns: i64) -> Self {
        Self::counting(WhatTheTickCounts::TheProjectsBeat, period_ns)
    }

    /// Ticks that count `counts`, `period_ns` apart.
    pub fn counting(counts: WhatTheTickCounts, period_ns: i64) -> Self {
        Self {
            period_ns,
            previous_pace_ns: None,
            previous_index: None,
            counts,
            dt_is_counted: HowDtIsCounted::ByPaceTime,
        }
    }

    /// Ticks that count `counts`, each run's `dt` `period_ns` times the ticks
    /// since the previous run's, whatever the pace time between them.
    pub fn counting_the_beats_period_per_tick(counts: WhatTheTickCounts, period_ns: i64) -> Self {
        Self {
            dt_is_counted: HowDtIsCounted::ByTheBeatsPeriodPerTick,
            ..Self::counting(counts, period_ns)
        }
    }

    /// Ticks that count `counts` on the beat as `driven` drives it, each run's
    /// `dt` counted as [`HowDtIsCounted::on_the_beat_as_it_is_driven`] says.
    pub fn on_the_beat_as_it_is_driven(
        counts: WhatTheTickCounts,
        driven: &ProjectBeatAsItIsDriven,
    ) -> Self {
        Self {
            dt_is_counted: HowDtIsCounted::on_the_beat_as_it_is_driven(driven),
            ..Self::counting(counts, driven.beat.period_ns_rounded())
        }
    }

    /// These ticks counted on from the node's previous run on the beat, on
    /// `previous`, made while something else drove it or its ticks were counted
    /// from elsewhere, so the next run's `dt` spans the time since; as they are
    /// with no run before.
    pub fn after_a_run_on(self, previous: Option<ProjectBeatTick>) -> Self {
        Self {
            previous_pace_ns: previous.map(|previous| previous.pace_ns),
            previous_index: previous.map(|previous| previous.index),
            ..self
        }
    }

    /// The tick of a run due at `pace_ns` as tick `index`, after
    /// `ticks_skipped` were skipped.
    pub fn of_a_run_due(&mut self, index: i64, pace_ns: i64, ticks_skipped: u64) -> TickOfARun {
        let dt_ns = match self.dt_is_counted {
            HowDtIsCounted::ByPaceTime => self
                .previous_pace_ns
                .map_or(self.period_ns, |previous| pace_ns.saturating_sub(previous)),
            HowDtIsCounted::ByTheBeatsPeriodPerTick => {
                self.previous_index.map_or(self.period_ns, |previous| {
                    self.period_ns
                        .saturating_mul(index.saturating_sub(previous).max(0))
                })
            }
        };
        self.previous_pace_ns = Some(pace_ns);
        self.previous_index = Some(index);
        TickOfARun {
            index,
            pace_ns,
            dt_ns,
            ticks_skipped,
            counts: self.counts,
        }
    }
}

thread_local! {
    static THE_TICK_OF_THE_RUN_IN_PROGRESS: Cell<Option<TickOfARun>> = const { Cell::new(None) };
}

/// The tick of the run in progress on this thread, or `None` outside one: in a
/// manual node, a reactive node that does not follow the beat, or between runs.
pub fn tick_of_the_run_in_progress() -> Option<TickOfARun> {
    THE_TICK_OF_THE_RUN_IN_PROGRESS.with(Cell::get)
}

/// The index of the tick of the project's beat the run in progress on this
/// thread is on; `None` outside a run on the beat.
pub fn beat_tick_of_the_run_in_progress() -> Option<i64> {
    beat_tick_a_message_written_now_carries().map(|tick| tick.index)
}

/// The tick of the project's beat the run in progress on this thread is on,
/// with the time it has there, which every message it writes carries; `None`
/// outside a run on the beat.
pub(crate) fn beat_tick_a_message_written_now_carries() -> Option<BeatTickAMessageWasWrittenOn> {
    tick_of_the_run_in_progress()
        .filter(|tick| tick.counts != WhatTheTickCounts::AnIntervalOfItsOwn)
        .map(|tick| BeatTickAMessageWasWrittenOn {
            index: tick.index,
            pace_ns: tick.pace_ns,
        })
}

/// The tick of the project's beat the run in progress on this thread is on,
/// past which its `newest` reads take nothing: a run of a reactive node that
/// follows the beat, of a continuous node on the ticks of device frames, or of
/// one on the timer of a beat its clock names a source of or function nodes
/// feed it on; `None` outside such a run.
pub fn beat_tick_a_run_reads_up_to() -> Option<i64> {
    tick_of_the_run_in_progress()
        .filter(|tick| {
            matches!(
                tick.counts,
                WhatTheTickCounts::TheProjectsBeatFollowedFromItsInputs
                    | WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames
                    | WhatTheTickCounts::TheProjectsBeatOnItsTimerReadUpToTheTick
            )
        })
        .map(|tick| tick.index)
}

/// Run `run` as the run on `tick`, which [`tick_of_the_run_in_progress`]
/// answers until it returns or unwinds.
pub fn run_on_a_tick<R>(tick: TickOfARun, run: impl FnOnce() -> R) -> R {
    struct ClearedWhenTheRunEnds(Option<TickOfARun>);
    impl Drop for ClearedWhenTheRunEnds {
        fn drop(&mut self) {
            THE_TICK_OF_THE_RUN_IN_PROGRESS.with(|cell| cell.set(self.0));
        }
    }
    let _cleared = ClearedWhenTheRunEnds(
        THE_TICK_OF_THE_RUN_IN_PROGRESS.with(|cell| cell.replace(Some(tick))),
    );
    run()
}
