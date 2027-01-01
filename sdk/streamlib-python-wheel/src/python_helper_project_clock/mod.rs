// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The clock of the project this helper's node runs in, as `ctx.time`, the
//! implicit write stamp, `ctx.project_clock` and `ctx.tick` read it.
//!
//! A helper process hosts one node of one project, so the clock it adopts at
//! `setup` is the process's own. Before it adopts one, project time is the
//! machine's monotonic clock.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use pyo3::prelude::*;
use streamlib::sdk::context::{
    BeatTickPublishedAfter, ProjectBeat, ProjectBeatAsItIsDriven, ProjectClockReading,
    beat_of_a_published_clock, machine_time_ns_a_published_clock_reaches,
    pace_time_ns_on_a_published_clock, project_clock_reading_of_a_published_clock,
    project_time_ns_at_a_pace_time_on_a_published_clock, project_time_ns_on_a_published_clock,
    step_open_to_depth_on_a_published_clock,
};
use streamlib::sdk::execution::continuous_schedule::{
    TickOfARun, WhatTheTickCounts, tick_of_the_run_in_progress,
};
use streamlib::sdk::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;
use streamlib::sdk::iceoryx2::{
    ProjectClockBoardEntry, ProjectClockBoardReader, ProjectRenderSubmissionsBoardEntry,
};

use crate::python_logging::monotonic_clock_now_ns;

/// The board this helper reads its project's clock off; unset until `setup` adopts it.
static PROJECT_CLOCK_BOARD_THIS_HELPER_READS: OnceLock<ProjectClockBoardReader> = OnceLock::new();

/// Read this helper's project clock off `board` from now on.
pub(crate) fn adopt_the_project_clock_board(board: ProjectClockBoardReader) -> Result<(), String> {
    PROJECT_CLOCK_BOARD_THIS_HELPER_READS
        .set(board)
        .map_err(|board| {
            format!(
                "this helper already reads its project's clock off a board, so the board {:?} \
                 cannot be adopted as a second",
                board.service_name()
            )
        })
}

/// Project time now, in nanoseconds.
pub(crate) fn helper_project_clock_now_ns() -> i64 {
    on_the_adopted_board_or_the_machine_clock(
        machine_monotonic_now_ns,
        project_time_ns_on_a_published_clock,
        |machine_now_ns| machine_now_ns,
    )
}

/// The project time of the tick of the beat, or of the step, the run in progress on this thread
/// is on: what a function node evaluated for that run takes as now, so its answer is the one of
/// the frame being made and not of the moment it was asked. `None` outside such a run, and in
/// one on an interval of the node's own.
pub(crate) fn helper_project_time_ns_of_the_tick_in_progress() -> Option<i64> {
    tick_of_the_run_in_progress()
        .filter(|tick| tick.counts != WhatTheTickCounts::AnIntervalOfItsOwn)
        .map(|tick| time_ns_of_the_tick(tick, PROJECT_CLOCK_BOARD_THIS_HELPER_READS.get()))
}

/// Project time at `machine_instant_ns`, a reading of the machine's monotonic
/// clock, as the clock runs now.
pub(crate) fn helper_project_time_ns_of_a_machine_instant(machine_instant_ns: i64) -> i64 {
    on_the_adopted_board_or_the_machine_clock(
        || machine_instant_ns,
        project_time_ns_on_a_published_clock,
        |machine_now_ns| machine_now_ns,
    )
}

/// Pace time now, in nanoseconds: what this helper's scheduling runs on, which a held project
/// time does not stop.
fn helper_project_clock_pace_now_ns() -> i64 {
    on_the_adopted_board_or_the_machine_clock(
        machine_monotonic_now_ns,
        pace_time_ns_on_a_published_clock,
        |machine_now_ns| machine_now_ns,
    )
}

/// `on_the_board` of the board this helper adopted at the machine time `machine_ns` reads, or
/// `before_a_board` of that machine time before it adopts one, when its project time is the
/// machine's clock.
/// The machine time is read while the board holds one entry no hold, release or rescale is
/// replacing, so one published meanwhile can never set a reading of now back.
fn on_the_adopted_board_or_the_machine_clock<T>(
    machine_ns: impl Fn() -> i64,
    on_the_board: impl FnOnce(&ProjectClockBoardEntry, i64) -> T,
    before_a_board: impl FnOnce(i64) -> T,
) -> T {
    on_a_board_or_the_machine_clock(
        PROJECT_CLOCK_BOARD_THIS_HELPER_READS.get(),
        machine_ns,
        on_the_board,
        before_a_board,
    )
}

/// [`on_the_adopted_board_or_the_machine_clock`], of `board`.
fn on_a_board_or_the_machine_clock<T>(
    board: Option<&ProjectClockBoardReader>,
    machine_ns: impl Fn() -> i64,
    on_the_board: impl FnOnce(&ProjectClockBoardEntry, i64) -> T,
    before_a_board: impl FnOnce(i64) -> T,
) -> T {
    match board {
        Some(board) => board.read_at_a_machine_time(machine_ns, on_the_board),
        None => before_a_board(machine_ns()),
    }
}

fn machine_monotonic_now_ns() -> i64 {
    monotonic_clock_now_ns() as i64
}

/// Machine nanoseconds until this helper's project clock reaches pace time
/// `pace_deadline_ns`, as the clock runs now; zero or less once it has.
fn machine_nanoseconds_until_this_helpers_project_clock_reaches(pace_deadline_ns: i64) -> i64 {
    on_the_adopted_board_or_the_machine_clock(
        machine_monotonic_now_ns,
        |published, machine_now_ns| {
            machine_time_ns_a_published_clock_reaches(published, pace_deadline_ns, machine_now_ns)
                .saturating_sub(machine_now_ns)
        },
        |machine_now_ns| pace_deadline_ns.saturating_sub(machine_now_ns),
    )
}

/// This helper's project clock, as its scheduling loop paces on it.
pub(crate) struct HelperProcessProjectClock;

impl ClockANodeSchedulingLoopPacesOn for HelperProcessProjectClock {
    fn pace_now_ns(&self) -> i64 {
        helper_project_clock_pace_now_ns()
    }

    fn machine_ns_until(&self, deadline_ns: i64) -> i64 {
        machine_nanoseconds_until_this_helpers_project_clock_reaches(deadline_ns)
    }

    fn runs_behind_the_step_barrier(&self) -> bool {
        helper_project_clock_reading().step_ns.is_some()
    }

    fn beat(&self) -> ProjectBeat {
        on_the_adopted_board_or_the_machine_clock(
            || 0,
            |published, _| beat_of_a_published_clock(published),
            |_| ProjectBeat::DEFAULT,
        )
    }

    fn beat_as_it_is_driven(&self) -> ProjectBeatAsItIsDriven {
        on_the_adopted_board_or_the_machine_clock(
            || 0,
            |published, _| ProjectBeatAsItIsDriven::read_off_the_board(published),
            |_| ProjectBeatAsItIsDriven::by_its_timer_from_pace_time_zero(ProjectBeat::DEFAULT),
        )
    }
}

/// Whether this helper's project is recorded, as its board says now; `false` before it adopts one.
pub(crate) fn this_helpers_project_is_recorded() -> bool {
    PROJECT_CLOCK_BOARD_THIS_HELPER_READS
        .get()
        .is_some_and(ProjectClockBoardReader::read_whether_the_project_is_recorded)
}

/// Whether this helper's project clock names a node whose device frames drive its beat, as its
/// board holds it now; `false` before it adopts a board.
pub(crate) fn helper_project_clock_names_a_beat_source() -> bool {
    HelperProcessProjectClock
        .beat_as_it_is_driven()
        .names_a_beat_source()
}

/// The newest tick a device frame brought on this helper's project clock, once it is later
/// than `after`.
pub(crate) fn helper_project_clock_beat_tick_published_after(
    after: Option<i64>,
) -> BeatTickPublishedAfter {
    HelperProcessProjectClock
        .beat_as_it_is_driven()
        .beat_tick_published_after(after)
}

/// How deep this helper's node sits among its project's nodes that run in each
/// step, the continuous nodes and the reactive nodes following them, as the
/// runtime last told it; a node runs in a step once the step's open wave
/// reaches its depth.
static DEPTH_OF_THIS_HELPERS_NODE_IN_EACH_STEP: AtomicU32 = AtomicU32::new(0);

/// Note the depth the runtime told this helper its node runs at in each step.
#[pyfunction]
pub(crate) fn set_the_depth_of_this_helpers_node_in_each_step(depth: u32) {
    DEPTH_OF_THIS_HELPERS_NODE_IN_EACH_STEP.store(depth, Ordering::Release);
}

/// How deep this helper's node sits in each step.
pub(crate) fn depth_of_this_helpers_node_in_each_step() -> u32 {
    DEPTH_OF_THIS_HELPERS_NODE_IN_EACH_STEP.load(Ordering::Acquire)
}

/// The inbound links of this helper's reactive node from nodes on its
/// project's beat, as the runtime last told it; `None` until told.
static BEAT_INBOUND_LINKS_OF_THIS_HELPERS_NODE: parking_lot::RwLock<Option<Arc<[String]>>> =
    parking_lot::RwLock::new(None);

/// Note the inbound links from nodes on its project's beat the runtime told
/// this helper its reactive node waits on for each tick.
#[pyfunction]
pub(crate) fn set_the_beat_inbound_links_of_this_helpers_node(link_ids: Vec<String>) {
    *BEAT_INBOUND_LINKS_OF_THIS_HELPERS_NODE.write() = Some(link_ids.into());
}

/// The inbound links from nodes on its project's beat this helper's reactive
/// node waits on for each tick; `None` until the runtime told it.
pub(crate) fn beat_inbound_links_of_this_helpers_node() -> Option<Arc<[String]>> {
    BEAT_INBOUND_LINKS_OF_THIS_HELPERS_NODE.read().clone()
}

/// The step this helper's project clock holds open to its node; `None` when
/// it runs free of the step barrier, or before the step's open wave reaches
/// the node's depth.
pub(crate) fn helper_project_clock_step_open_to_its_node() -> Option<u64> {
    match PROJECT_CLOCK_BOARD_THIS_HELPER_READS.get() {
        Some(board) => step_open_to_depth_on_a_published_clock(
            &board.read(),
            depth_of_this_helpers_node_in_each_step(),
        ),
        None => None,
    }
}

/// Which clock this helper's project runs on and where it stands.
fn helper_project_clock_reading() -> ProjectClockReading {
    match PROJECT_CLOCK_BOARD_THIS_HELPER_READS.get() {
        Some(board) => project_clock_reading_of_a_published_clock(&board.read()),
        None => ProjectClockReading {
            mode: "real",
            scale: 1.0,
            step_ns: None,
            step_index: None,
        },
    }
}

/// Which clock the node's project runs on and where it stands, read when asked.
#[pyclass(name = "ProjectClockReading", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonProjectClockReading {
    reading: ProjectClockReading,
}

impl PythonProjectClockReading {
    /// The helper's project clock as it stands now.
    pub(crate) fn now() -> Self {
        Self {
            reading: helper_project_clock_reading(),
        }
    }
}

#[pymethods]
impl PythonProjectClockReading {
    /// `"real"`, `"scaled"` or `"stepped"`.
    #[getter]
    fn mode(&self) -> &'static str {
        self.reading.mode
    }

    /// Project seconds per machine second; 1.0 when real.
    #[getter]
    fn scale(&self) -> f64 {
        self.reading.scale
    }

    /// Project nanoseconds per step, or `None` when the clock does not step.
    #[getter]
    fn step_ns(&self) -> Option<u64> {
        self.reading.step_ns
    }

    /// The step open now, or `None` when the clock does not step.
    #[getter]
    fn step_index(&self) -> Option<u64> {
        self.reading.step_index
    }
}

/// The tick the continuous run in progress is for, as `ctx.tick` reads it.
#[pyclass(name = "TickOfARun", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonTickOfARun {
    tick: TickOfARun,
    time_ns: i64,
}

thread_local! {
    /// The tick this thread's run last read, and the project time it was due at.
    static TICK_LAST_READ_AND_ITS_TIME_NS: Cell<Option<(TickOfARun, i64)>> =
        const { Cell::new(None) };
}

/// The project time `tick` was due at on `board`, worked out once for a run, so a hold or a
/// release while it runs changes no later read of it.
fn time_ns_of_the_tick(tick: TickOfARun, board: Option<&ProjectClockBoardReader>) -> i64 {
    TICK_LAST_READ_AND_ITS_TIME_NS.with(|last_read| {
        if let Some((read, time_ns)) = last_read.get()
            && read == tick
        {
            return time_ns;
        }
        let time_ns = on_a_board_or_the_machine_clock(
            board,
            machine_monotonic_now_ns,
            |published, _| {
                project_time_ns_at_a_pace_time_on_a_published_clock(published, tick.pace_ns)
            },
            |_| tick.pace_ns,
        );
        last_read.set(Some((tick, time_ns)));
        time_ns
    })
}

impl PythonTickOfARun {
    /// The tick of the run in progress on this thread, or `None` outside a
    /// continuous run.
    pub(crate) fn of_the_run_in_progress() -> Option<Self> {
        Self::of_the_run_in_progress_on(PROJECT_CLOCK_BOARD_THIS_HELPER_READS.get())
    }

    fn of_the_run_in_progress_on(board: Option<&ProjectClockBoardReader>) -> Option<Self> {
        tick_of_the_run_in_progress().map(|tick| Self {
            tick,
            time_ns: time_ns_of_the_tick(tick, board),
        })
    }
}

#[pymethods]
impl PythonTickOfARun {
    /// Which tick: the beat's tick index, the step's index when the clock
    /// steps, or the run's count on an interval of the node's own.
    #[getter]
    fn index(&self) -> i64 {
        self.tick.index
    }

    /// The project time the run was due at, in nanoseconds: the same for every
    /// node on this tick, however late a node starts, and where project time
    /// was held for a run due while it is held.
    #[getter]
    fn time_ns(&self) -> i64 {
        self.time_ns
    }

    /// Nanoseconds since this node's previous run was due, skipped ticks
    /// included, at the project's pace: it goes on while project time is held.
    #[getter]
    fn dt_ns(&self) -> i64 {
        self.tick.dt_ns
    }

    /// `dt_ns` in seconds, for moving by a speed: `position += velocity * tick.dt`.
    #[getter]
    fn dt(&self) -> f64 {
        self.tick.dt_ns as f64 / 1e9
    }

    /// Ticks of the project's beat skipped just before this run.
    #[getter]
    fn ticks_skipped(&self) -> u64 {
        self.tick.ticks_skipped
    }
}

/// The GPU submissions of the project's renders as its engine last published them on the board
/// this helper adopted, as `ctx.render_submissions` reads them.
#[pyclass(name = "RenderSubmissionsReading", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonRenderSubmissionsReading {
    published: ProjectRenderSubmissionsBoardEntry,
}

impl PythonRenderSubmissionsReading {
    /// The render submissions as they stand now, or `None` before this helper adopts a board.
    pub(crate) fn now() -> Option<Self> {
        PROJECT_CLOCK_BOARD_THIS_HELPER_READS
            .get()
            .map(|board| Self {
                published: board.read_the_render_submissions(),
            })
    }
}

#[pymethods]
impl PythonRenderSubmissionsReading {
    /// How many render submissions the engine published; 0 before the first.
    #[getter]
    fn submissions_published(&self) -> u64 {
        self.published.submissions_published
    }

    /// When the newest went to the GPU's queue, on the clock `monotonic_now_ns` reads.
    #[getter]
    fn newest_submitted_at_ns(&self) -> i64 {
        self.published.newest_submitted_at_machine_ns
    }

    /// How long after the same render's submission before it the newest went; 0 for a render's
    /// first.
    #[getter]
    fn newest_render_cadence_ns(&self) -> i64 {
        self.published.newest_render_cadence_ns
    }

    /// How long the GPU is expected to take on the newest; 0 before the render's times came back.
    #[getter]
    fn newest_gpu_execution_ns(&self) -> i64 {
        self.published.newest_gpu_execution_ns
    }

    /// When the GPU is expected to have finished every render submission published, on the clock
    /// `monotonic_now_ns` reads.
    #[getter]
    fn gpu_free_of_the_renders_at_ns(&self) -> i64 {
        self.published.gpu_free_of_the_renders_at_machine_ns
    }

    /// The frames of the newest's render still on the GPU when it went, the newest included.
    #[getter]
    fn frames_in_flight_at_the_newest(&self) -> u32 {
        self.published.frames_in_flight_at_the_newest
    }
}

#[cfg(test)]
mod tests;
