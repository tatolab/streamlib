// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The tick a continuous node's run, or the run of a reactive node that follows
//! the beat, is for, which the node reads while the run lasts: the same values
//! for every node on the same tick, so motion moves by the tick's exact time
//! rather than by when a node read the clock.

use std::cell::Cell;

#[cfg(test)]
mod tests;

/// The tick one run of a continuous node is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickOfARun {
    /// Which tick: the beat's tick index on the project's beat, the step's
    /// index behind the step barrier, or the run's count on an interval of the
    /// node's own.
    pub index: i64,
    /// The project time the run was due at, in nanoseconds: the tick's exact
    /// time, not when the run began.
    pub pace_ns: i64,
    /// Project nanoseconds since the node's previous run was due, so skipped
    /// ticks are included; one period of its pace for its first run.
    pub dt_ns: i64,
    /// Ticks of the project's beat skipped just before this run, because the
    /// run before it went past them.
    pub ticks_skipped: u64,
    /// Whether the run is on a tick of the project's beat, so `index` is the
    /// beat's tick (or the step's, behind the step barrier) and what it writes
    /// carries that tick; false for a run on an interval of the node's own.
    pub on_the_projects_beat: bool,
}

/// The ticks a node's runs are for, each with the time since the one before.
#[derive(Debug, Clone, Copy)]
pub struct TicksOfANodesRuns {
    period_ns: i64,
    previous_pace_ns: Option<i64>,
    on_the_projects_beat: bool,
}

impl TicksOfANodesRuns {
    /// Ticks of runs on an interval of the node's own, `period_ns` long.
    pub fn with_a_period_of(period_ns: i64) -> Self {
        Self {
            period_ns,
            previous_pace_ns: None,
            on_the_projects_beat: false,
        }
    }

    /// Ticks of runs on the project's beat, or on its steps, `period_ns` apart.
    pub fn on_the_projects_beat_with_a_period_of(period_ns: i64) -> Self {
        Self {
            on_the_projects_beat: true,
            ..Self::with_a_period_of(period_ns)
        }
    }

    /// The tick of a run due at `pace_ns` as tick `index`, after
    /// `ticks_skipped` were skipped.
    pub fn of_a_run_due(&mut self, index: i64, pace_ns: i64, ticks_skipped: u64) -> TickOfARun {
        let dt_ns = self
            .previous_pace_ns
            .map_or(self.period_ns, |previous| pace_ns.saturating_sub(previous));
        self.previous_pace_ns = Some(pace_ns);
        TickOfARun {
            index,
            pace_ns,
            dt_ns,
            ticks_skipped,
            on_the_projects_beat: self.on_the_projects_beat,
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

/// The tick of the project's beat the run in progress on this thread is on,
/// which every message it writes carries; `None` outside a run on the beat.
pub fn beat_tick_of_the_run_in_progress() -> Option<i64> {
    tick_of_the_run_in_progress()
        .filter(|tick| tick.on_the_projects_beat)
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
