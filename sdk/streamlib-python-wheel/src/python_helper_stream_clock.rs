// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The clock of the stream this helper's node runs in, as `ctx.time`, the
//! implicit write stamp and `ctx.stream_clock` read it.
//!
//! A helper process hosts one node of one stream, so the clock it adopts at
//! `setup` is the process's own. Before it adopts one, stream time is the
//! machine's monotonic clock.

use std::sync::OnceLock;

use pyo3::prelude::*;
use streamlib::sdk::context::{
    ProjectClockReading, machine_time_ns_a_published_clock_reaches,
    pace_time_ns_on_a_published_clock, stream_clock_reading_of_a_published_clock,
    stream_time_ns_on_a_published_clock,
};
use streamlib::sdk::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;
use streamlib::sdk::iceoryx2::{StreamClockBoardEntry, StreamClockBoardReader};

use crate::python_logging::monotonic_clock_now_ns;

/// The board this helper reads its stream's clock off; unset until `setup` adopts it.
static STREAM_CLOCK_BOARD_THIS_HELPER_READS: OnceLock<StreamClockBoardReader> = OnceLock::new();

/// Read this helper's stream clock off `board` from now on.
pub(crate) fn adopt_the_stream_clock_board(board: StreamClockBoardReader) -> Result<(), String> {
    STREAM_CLOCK_BOARD_THIS_HELPER_READS
        .set(board)
        .map_err(|board| {
            format!(
                "this helper already reads its stream's clock off a board, so the board {:?} \
                 cannot be adopted as a second",
                board.service_name()
            )
        })
}

/// Stream time now, in nanoseconds.
pub(crate) fn helper_stream_clock_now_ns() -> i64 {
    on_the_adopted_board_or_the_machine_clock(
        machine_monotonic_now_ns,
        stream_time_ns_on_a_published_clock,
        |machine_now_ns| machine_now_ns,
    )
}

/// Stream time at `machine_instant_ns`, a reading of the machine's monotonic
/// clock, as the clock runs now.
pub(crate) fn helper_stream_time_ns_of_a_machine_instant(machine_instant_ns: i64) -> i64 {
    on_the_adopted_board_or_the_machine_clock(
        || machine_instant_ns,
        stream_time_ns_on_a_published_clock,
        |machine_now_ns| machine_now_ns,
    )
}

/// Pace time now, in nanoseconds: what this helper's scheduling runs on, which a held stream
/// time does not stop.
fn helper_stream_clock_pace_now_ns() -> i64 {
    on_the_adopted_board_or_the_machine_clock(
        machine_monotonic_now_ns,
        pace_time_ns_on_a_published_clock,
        |machine_now_ns| machine_now_ns,
    )
}

/// `on_the_board` of the board this helper adopted at the machine time `machine_ns` reads, or
/// `before_a_board` of that machine time before it adopts one, when its stream time is the
/// machine's clock.
/// The machine time is read while the board holds one entry no hold, release or rescale is
/// replacing, so one published meanwhile can never set a reading of now back.
fn on_the_adopted_board_or_the_machine_clock<T>(
    machine_ns: impl Fn() -> i64,
    on_the_board: impl FnOnce(&StreamClockBoardEntry, i64) -> T,
    before_a_board: impl FnOnce(i64) -> T,
) -> T {
    match STREAM_CLOCK_BOARD_THIS_HELPER_READS.get() {
        Some(board) => board.read_at_a_machine_time(machine_ns, on_the_board),
        None => before_a_board(machine_ns()),
    }
}

fn machine_monotonic_now_ns() -> i64 {
    monotonic_clock_now_ns() as i64
}

/// Machine nanoseconds until this helper's stream clock reaches pace time
/// `pace_deadline_ns`, as the clock runs now; zero or less once it has.
fn machine_nanoseconds_until_this_helpers_stream_clock_reaches(pace_deadline_ns: i64) -> i64 {
    on_the_adopted_board_or_the_machine_clock(
        machine_monotonic_now_ns,
        |published, machine_now_ns| {
            machine_time_ns_a_published_clock_reaches(published, pace_deadline_ns, machine_now_ns)
                .saturating_sub(machine_now_ns)
        },
        |machine_now_ns| pace_deadline_ns.saturating_sub(machine_now_ns),
    )
}

/// This helper's stream clock, as its scheduling loop paces on it.
pub(crate) struct HelperProcessStreamClock;

impl ClockANodeSchedulingLoopPacesOn for HelperProcessStreamClock {
    fn pace_now_ns(&self) -> i64 {
        helper_stream_clock_pace_now_ns()
    }

    fn machine_ns_until(&self, deadline_ns: i64) -> i64 {
        machine_nanoseconds_until_this_helpers_stream_clock_reaches(deadline_ns)
    }

    fn runs_behind_the_step_barrier(&self) -> bool {
        helper_stream_clock_reading().step_ns.is_some()
    }
}

/// The step this helper's stream clock has open; `None` when it runs free of
/// the step barrier.
pub(crate) fn helper_stream_clock_open_step_index() -> Option<u64> {
    helper_stream_clock_reading().step_index
}

/// Which clock this helper's stream runs on and where it stands.
fn helper_stream_clock_reading() -> ProjectClockReading {
    match STREAM_CLOCK_BOARD_THIS_HELPER_READS.get() {
        Some(board) => stream_clock_reading_of_a_published_clock(&board.read()),
        None => ProjectClockReading {
            mode: "real",
            scale: 1.0,
            step_ns: None,
            step_index: None,
        },
    }
}

/// Which clock the node's stream runs on and where it stands, read when asked.
#[pyclass(name = "ProjectClockReading", module = "tatolab.stream", frozen)]
pub(crate) struct PythonStreamClockReading {
    reading: ProjectClockReading,
}

impl PythonStreamClockReading {
    /// The helper's stream clock as it stands now.
    pub(crate) fn now() -> Self {
        Self {
            reading: helper_stream_clock_reading(),
        }
    }
}

#[pymethods]
impl PythonStreamClockReading {
    /// `"real"`, `"scaled"` or `"stepped"`.
    #[getter]
    fn mode(&self) -> &'static str {
        self.reading.mode
    }

    /// Stream seconds per machine second; 1.0 when real.
    #[getter]
    fn scale(&self) -> f64 {
        self.reading.scale
    }

    /// Stream nanoseconds per step, or `None` when the clock does not step.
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
