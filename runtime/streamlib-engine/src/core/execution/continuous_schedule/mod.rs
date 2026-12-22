// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a continuous node runs: once on each tick of its project's beat, or
//! on an interval of its own.

use crate::core::context::{AnchoredProjectBeat, ProjectBeatTick};

#[cfg(test)]
mod tests;
mod tick_of_a_run;

pub(crate) use tick_of_a_run::beat_tick_a_message_written_now_carries;
pub use tick_of_a_run::{
    HowDtIsCounted, TickOfARun, TicksOfANodesRuns, WhatTheTickCounts, beat_tick_a_run_reads_up_to,
    beat_tick_of_the_run_in_progress, run_on_a_tick, tick_of_the_run_in_progress,
};

/// What a continuous node runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuousPace {
    /// Its own interval: a real-time schedule such as an audio block, a poll
    /// or a rundown, which keeps its timing whatever the project's beat.
    Interval { interval_ns: i64 },
    /// The project's beat, when it declares no interval: one run each tick,
    /// its ticks counted from the anchor its timer counts them from.
    TheProjectsBeat(AnchoredProjectBeat),
}

impl ContinuousPace {
    /// The pace of a node declaring `interval_ms`, zero for none, in a project
    /// beating `beat`.
    pub fn of(interval_ms: u32, beat: impl Into<AnchoredProjectBeat>) -> Self {
        if interval_ms > 0 {
            Self::Interval {
                interval_ns: i64::from(interval_ms) * 1_000_000,
            }
        } else {
            Self::TheProjectsBeat(beat.into())
        }
    }

    /// Pace time between two runs that keep up: the interval, or the beat's
    /// period rounded to a nanosecond.
    pub fn period_ns(&self) -> i64 {
        match self {
            Self::Interval { interval_ns } => *interval_ns,
            Self::TheProjectsBeat(beat) => beat.period_ns_rounded(),
        }
    }

    /// The ticks of runs on this pace: on the project's beat, or on the
    /// node's own interval.
    pub fn ticks_of_its_runs(&self) -> TicksOfANodesRuns {
        match self {
            Self::Interval { interval_ns } => TicksOfANodesRuns::with_a_period_of(*interval_ns),
            Self::TheProjectsBeat(beat) => {
                TicksOfANodesRuns::on_the_projects_beat_with_a_period_of(beat.period_ns_rounded())
            }
        }
    }
}

/// When a continuous node free of the step barrier runs next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuousSchedule {
    /// On its own interval, next at pace time `deadline_ns` as its
    /// `run_index`th run.
    OnItsInterval {
        interval_ns: i64,
        deadline_ns: i64,
        run_index: i64,
    },
    /// On the project's beat, next on `tick`.
    OnTheProjectsBeat {
        beat: AnchoredProjectBeat,
        tick: ProjectBeatTick,
        ticks_skipped: u64,
    },
}

impl ContinuousSchedule {
    /// A schedule whose first run is due at pace time `pace_now_ns`: at once
    /// on an interval, and on the beat's tick fallen by then.
    pub fn starting_at(pace: ContinuousPace, pace_now_ns: i64) -> Self {
        match pace {
            ContinuousPace::Interval { interval_ns } => Self::OnItsInterval {
                interval_ns,
                deadline_ns: pace_now_ns,
                run_index: 0,
            },
            ContinuousPace::TheProjectsBeat(beat) => Self::OnTheProjectsBeat {
                beat,
                tick: beat.tick_at(pace_now_ns),
                ticks_skipped: 0,
            },
        }
    }

    /// The pace time the next run is due at.
    pub fn deadline_ns(&self) -> i64 {
        match self {
            Self::OnItsInterval { deadline_ns, .. } => *deadline_ns,
            Self::OnTheProjectsBeat { tick, .. } => tick.pace_ns,
        }
    }

    /// Which tick the next run is for: the beat's tick index, or the run's
    /// count on an interval.
    pub fn index_due(&self) -> i64 {
        match self {
            Self::OnItsInterval { run_index, .. } => *run_index,
            Self::OnTheProjectsBeat { tick, .. } => tick.index,
        }
    }

    /// Move on past the run just due, which ended at pace time `pace_now_ns`;
    /// the ticks of the beat it went past, skipped and never caught up.
    pub fn after_a_run_ended_at(&mut self, pace_now_ns: i64) -> u64 {
        match self {
            Self::OnItsInterval {
                interval_ns,
                deadline_ns,
                run_index,
            } => {
                *deadline_ns = next_continuous_deadline_ns(*deadline_ns, *interval_ns, pace_now_ns);
                *run_index = run_index.saturating_add(1);
                0
            }
            Self::OnTheProjectsBeat {
                beat,
                tick,
                ticks_skipped,
            } => {
                let (next, skipped) = beat.tick_after(*tick, pace_now_ns);
                *tick = next;
                *ticks_skipped = ticks_skipped.saturating_add(skipped);
                skipped
            }
        }
    }

    /// Ticks of the beat skipped since the schedule started; none on an interval.
    pub fn ticks_skipped(&self) -> u64 {
        match self {
            Self::OnItsInterval { .. } => 0,
            Self::OnTheProjectsBeat { ticks_skipped, .. } => *ticks_skipped,
        }
    }
}

/// The deadline of a continuous node's next run, from the deadline of the run that just finished
/// and the time it finished at: one interval on, or now when the run went past that.
pub fn next_continuous_deadline_ns(
    previous_deadline_ns: i64,
    interval_ns: i64,
    now_ns: i64,
) -> i64 {
    previous_deadline_ns.saturating_add(interval_ns).max(now_ns)
}
