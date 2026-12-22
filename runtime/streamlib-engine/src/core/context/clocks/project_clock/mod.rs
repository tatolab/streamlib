// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The clock one comp runs on, and the spec a graph names it by.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::{Condvar, Mutex, RwLock};
use streamlib_ipc_types::{
    PROJECT_CLOCK_BOARD_MODE_REAL, PROJECT_CLOCK_BOARD_MODE_SCALED,
    PROJECT_CLOCK_BOARD_MODE_STEPPED, ProjectClockBoardEntry,
};

use crate::core::media_clock::MediaClock;
use crate::core::{Error, Result};
use crate::iceoryx2::ProjectClockBoard;

mod device_frames_driving_the_beat;
#[cfg(test)]
mod device_frames_driving_the_beat_tests;
pub use device_frames_driving_the_beat::{DeviceFrameReport, DeviceFrameWritesHeldOff};
mod presentations_driving_the_beat;
#[cfg(test)]
mod presentations_driving_the_beat_tests;
pub use presentations_driving_the_beat::PresentationReported;
mod frame_program_compile_point;
#[cfg(test)]
mod frame_program_compile_point_tests;
mod frame_program_ticks_submitted_together;
#[cfg(test)]
pub(crate) use frame_program_compile_point::HowACollectionCompiles;
pub(crate) use frame_program_compile_point::{
    FrameProgramCompilePoint, FrameProgramTickAtTheCompilePoint, FrameProgramTickTurnToSubmit,
    FrameProgramWorkerNumber,
};
mod render_submissions;
#[cfg(test)]
mod render_submissions_tests;
#[cfg(test)]
mod step_progress_noted_in_any_process_tests;
pub(crate) use render_submissions::RenderSubmission;

use super::notes_counted_for_waiters::NotesCountedForWaiters;

pub use streamlib_runtime_client_contract::local_api_wire_contract::{
    AnchoredProjectBeat, DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS, ProjectBeat, ProjectBeatAnchor,
    ProjectBeatSource, ProjectBeatTick, ProjectClockSpec, ticks_passed_over_between,
};

/// Refuse `spec` when it names a value no clock can run on, or a mode this runtime does not run
/// yet, naming `project_id`.
pub fn refuse_a_project_clock_this_runtime_cannot_run(
    spec: &ProjectClockSpec,
    project_id: &str,
) -> Result<()> {
    match *spec {
        ProjectClockSpec::Real { .. } => Ok(()),
        ProjectClockSpec::Scaled { scale, step_ns } => {
            if !(scale.is_finite() && scale > 0.0) {
                return Err(Error::GraphError(format!(
                    "the project `{project_id}` names a scaled clock with scale {scale}; a \
                     scale is a finite number greater than zero"
                )));
            }
            if step_ns == 0 {
                return Err(Error::GraphError(format!(
                    "the project `{project_id}` names a scaled clock with a step of 0 ns; a \
                     step is greater than zero"
                )));
            }
            Ok(())
        }
        ProjectClockSpec::Stepped {
            step_ns,
            pace,
            stop_after_steps,
        } => {
            if step_ns == 0 {
                return Err(Error::GraphError(format!(
                    "the project `{project_id}` names a stepped clock with a step of 0 ns; a \
                     step is greater than zero"
                )));
            }
            if let Some(pace) = pace
                && !(pace.is_finite() && pace > 0.0)
            {
                return Err(Error::GraphError(format!(
                    "the project `{project_id}` names a stepped clock paced at {pace}; a pace \
                     is a finite number greater than zero, or absent to run unpaced"
                )));
            }
            if stop_after_steps == Some(0) {
                return Err(Error::GraphError(format!(
                    "the project `{project_id}` names a stepped clock that stops after 0 steps; \
                     a project runs at least one step"
                )));
            }
            Ok(())
        }
    }
}

/// Which clock a project runs on and where it stands, as a node reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectClockReading {
    /// `real`, `scaled` or `stepped`.
    pub mode: &'static str,
    /// Project seconds per machine second; 1.0 when real.
    pub scale: f64,
    /// Project nanoseconds per step, when the clock steps.
    pub step_ns: Option<u64>,
    /// The step open now, when the clock steps.
    pub step_index: Option<u64>,
}

/// Whether a published clock advances one step at a time behind the step
/// barrier: a stepped clock, or a scaled one faster than real time.
pub(crate) fn a_published_clock_runs_behind_the_step_barrier(
    published: &ProjectClockBoardEntry,
) -> bool {
    match published.mode {
        PROJECT_CLOCK_BOARD_MODE_STEPPED => true,
        PROJECT_CLOCK_BOARD_MODE_SCALED => f64::from_bits(published.scale_f64_bits) > 1.0,
        _ => false,
    }
}

/// Project time on a published clock, at machine monotonic time `machine_now_ns`: where it
/// was held while it is held, and its pace time less the time it spent held otherwise.
///
/// The one arithmetic the engine and every helper share, so a stamp taken in
/// either process lands on the same project time.
pub fn project_time_ns_on_a_published_clock(
    published: &ProjectClockBoardEntry,
    machine_now_ns: i64,
) -> i64 {
    if published.project_time_is_held() {
        return published.held_at_project_ns;
    }
    pace_time_ns_on_a_published_clock(published, machine_now_ns)
        .saturating_sub(published.project_ns_behind_the_pace)
}

/// Project time at the pace time `pace_ns` a tick was due at: where project time was held, for a
/// tick due while it is held, and the pace time less the time project time spent held otherwise.
pub fn project_time_ns_at_a_pace_time_on_a_published_clock(
    published: &ProjectClockBoardEntry,
    pace_ns: i64,
) -> i64 {
    let had_it_run_on = pace_ns.saturating_sub(published.project_ns_behind_the_pace);
    if published.project_time_is_held() {
        had_it_run_on.min(published.held_at_project_ns)
    } else {
        had_it_run_on
    }
}

/// Pace time on a published clock, at machine monotonic time `machine_now_ns`: where its scale
/// and steps have run it, whether or not its project time is held. Every node's scheduling runs
/// on it, so a held project time stops no node.
pub fn pace_time_ns_on_a_published_clock(
    published: &ProjectClockBoardEntry,
    machine_now_ns: i64,
) -> i64 {
    if a_published_clock_runs_behind_the_step_barrier(published) {
        return published
            .base_ns
            .saturating_add(project_ns_of_steps(published.step_index, published.step_ns));
    }
    match published.mode {
        PROJECT_CLOCK_BOARD_MODE_SCALED => {
            let scale = f64::from_bits(published.scale_f64_bits);
            let machine_elapsed_ns = machine_now_ns.saturating_sub(published.anchor_ns);
            published
                .base_ns
                .saturating_add((machine_elapsed_ns as f64 * scale) as i64)
        }
        _ => machine_now_ns,
    }
}

/// The multiple of real time a published clock's steps open at; `None` when
/// they open as fast as the barrier closes them, or the clock does not step.
fn pace_of_a_published_clocks_steps(published: &ProjectClockBoardEntry) -> Option<f64> {
    match published.mode {
        PROJECT_CLOCK_BOARD_MODE_STEPPED if published.pace_f64_bits != 0 => {
            Some(f64::from_bits(published.pace_f64_bits))
        }
        PROJECT_CLOCK_BOARD_MODE_SCALED
            if a_published_clock_runs_behind_the_step_barrier(published) =>
        {
            Some(f64::from_bits(published.scale_f64_bits))
        }
        _ => None,
    }
}

fn project_ns_of_steps(step_count: u64, step_ns: u64) -> i64 {
    step_count.saturating_mul(step_ns).min(i64::MAX as u64) as i64
}

fn machine_ns_of_steps_paced_at(step_count: u64, step_ns: u64, pace: f64) -> i64 {
    ((step_count as f64) * (step_ns as f64) / pace) as i64
}

/// The anchor that paces step `step_index` to open at `machine_now_ns`.
fn anchor_ns_pacing_the_step_to_open_at(
    machine_now_ns: i64,
    step_index: u64,
    step_ns: u64,
    pace: f64,
) -> i64 {
    machine_now_ns.saturating_sub(machine_ns_of_steps_paced_at(step_index, step_ns, pace))
}

/// The machine monotonic time at which `published` reaches pace time
/// `pace_deadline_ns`; `machine_now_ns` plus the pace time still to go when
/// the clock is not scaled.
pub fn machine_time_ns_a_published_clock_reaches(
    published: &ProjectClockBoardEntry,
    pace_deadline_ns: i64,
    machine_now_ns: i64,
) -> i64 {
    match published.mode {
        PROJECT_CLOCK_BOARD_MODE_SCALED => {
            let scale = f64::from_bits(published.scale_f64_bits);
            let pace_ns_from_base = pace_deadline_ns.saturating_sub(published.base_ns);
            published
                .anchor_ns
                .saturating_add((pace_ns_from_base as f64 / scale).ceil() as i64)
        }
        _ => machine_now_ns.saturating_add(
            pace_deadline_ns
                .saturating_sub(pace_time_ns_on_a_published_clock(published, machine_now_ns)),
        ),
    }
}

/// The clock one loaded project runs on, built at its start.
///
/// Its pace time is in the machine's monotonic epoch, derived from
/// [`MediaClock`] readings and step counts alone; in a real-time project it is
/// [`MediaClock::now`] itself. Project time, which nodes read and stamp with, is
/// the pace time until it is held, and stands where it was held while every node
/// keeps running on the pace.
pub struct ProjectClock {
    spec: RwLock<ProjectClockSpec>,
    published: RwLock<ProjectClockBoardEntry>,
    board_read_by_helpers: Option<ProjectClockBoard>,
    /// Mirrors [`a_published_clock_runs_behind_the_step_barrier`] on
    /// `published`, read without its lock.
    runs_behind_the_step_barrier: AtomicBool,
    step_barrier_position: Mutex<StepBarrierPosition>,
    a_step_opened: Condvar,
    /// How many times a node noted progress on its step, so the step
    /// coordinator wakes for it.
    step_progress_notes: NotesCountedForWaiters,
    device_frames_driving_the_beat:
        device_frames_driving_the_beat::DeviceFramesDrivingTheBeatOfAProjectClock,
    frame_program_compile_point: FrameProgramCompilePoint,
}

/// Where a clock stands behind the step barrier, as its runners wait on it.
#[derive(Debug, Clone, Copy, Default)]
struct StepBarrierPosition {
    /// How many steps have opened; the next to open is this one.
    steps_opened: u64,
    /// The step open now; `None` before one opens and while the clock runs
    /// free of the barrier.
    step_open_now: Option<u64>,
    /// The deepest continuous nodes that may run in the step open now.
    wave_open: u32,
}

impl StepBarrierPosition {
    /// The step open now to a node at `depth`, when it is later than `after`.
    fn holds_a_step_opened_after(&self, after: Option<u64>, depth: u32) -> Option<u64> {
        self.step_open_now
            .filter(|step_open_now| after.is_none_or(|after| *step_open_now > after))
            .filter(|_| self.wave_open >= depth)
    }
}

impl std::fmt::Debug for ProjectClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectClock")
            .field("spec", &*self.spec.read())
            .field("published", &*self.published.read())
            .field(
                "board_read_by_helpers",
                &self
                    .board_read_by_helpers
                    .as_ref()
                    .map(ProjectClockBoard::service_name),
            )
            .finish()
    }
}

impl ProjectClock {
    /// The clock `spec` names, started now: project time begins at the machine's
    /// monotonic now.
    pub fn starting_now(spec: ProjectClockSpec) -> Self {
        Self::starting_at(spec, machine_monotonic_now_ns())
    }

    /// The clock `spec` names, started at machine monotonic `machine_now_ns`.
    pub fn starting_at(spec: ProjectClockSpec, machine_now_ns: i64) -> Self {
        let beat = match spec {
            ProjectClockSpec::Real { beat, .. } => beat,
            ProjectClockSpec::Scaled { .. } | ProjectClockSpec::Stepped { .. } => {
                ProjectBeat::DEFAULT
            }
        };
        let published = match spec {
            ProjectClockSpec::Real { .. } => ProjectClockBoardEntry {
                mode: PROJECT_CLOCK_BOARD_MODE_REAL,
                scale_f64_bits: 1.0f64.to_bits(),
                base_ns: machine_now_ns,
                anchor_ns: machine_now_ns,
                ..ProjectClockBoardEntry::default()
            },
            ProjectClockSpec::Scaled { scale, step_ns } => ProjectClockBoardEntry {
                mode: PROJECT_CLOCK_BOARD_MODE_SCALED,
                step_ns,
                base_ns: machine_now_ns,
                anchor_ns: machine_now_ns,
                scale_f64_bits: scale.to_bits(),
                ..ProjectClockBoardEntry::default()
            },
            ProjectClockSpec::Stepped { step_ns, pace, .. } => ProjectClockBoardEntry {
                mode: PROJECT_CLOCK_BOARD_MODE_STEPPED,
                step_ns,
                base_ns: machine_now_ns,
                anchor_ns: machine_now_ns,
                scale_f64_bits: 1.0f64.to_bits(),
                pace_f64_bits: pace.map_or(0, f64::to_bits),
                ..ProjectClockBoardEntry::default()
            },
        };
        let published =
            super::project_beat_driven_by_its_source::published_with_what_drives_its_beat(
                ProjectClockBoardEntry {
                    beat_frames: beat.frames(),
                    beat_per_seconds: beat.per_seconds(),
                    ..published
                },
                &spec,
            );
        Self {
            spec: RwLock::new(spec),
            runs_behind_the_step_barrier: AtomicBool::new(
                a_published_clock_runs_behind_the_step_barrier(&published),
            ),
            published: RwLock::new(published),
            board_read_by_helpers: None,
            step_barrier_position: Mutex::new(StepBarrierPosition::default()),
            a_step_opened: Condvar::new(),
            step_progress_notes: NotesCountedForWaiters::default(),
            device_frames_driving_the_beat: Default::default(),
            frame_program_compile_point: FrameProgramCompilePoint::default(),
        }
    }

    /// This clock, published on `board` for the project's helpers to read.
    pub fn published_on(self, board: ProjectClockBoard) -> Self {
        board.publish(*self.published.read());
        Self {
            board_read_by_helpers: Some(board),
            ..self
        }
    }

    /// The service name of the board the project's helpers read this clock off;
    /// `None` until it is published on one.
    pub fn board_service_name_for_helpers(&self) -> Option<&str> {
        self.board_read_by_helpers
            .as_ref()
            .map(ProjectClockBoard::service_name)
    }

    /// The spec this clock runs.
    pub fn spec(&self) -> ProjectClockSpec {
        self.spec.read().clone()
    }

    /// Whether its spec runs it on real time.
    pub fn spec_is_real(&self) -> bool {
        self.spec.read().is_real()
    }

    /// The name of the mode its spec runs it in.
    pub fn spec_mode_name(&self) -> &'static str {
        self.spec.read().mode_name()
    }

    /// How many steps its spec stops after, for a stepped clock that stops.
    pub fn steps_its_spec_stops_after(&self) -> Option<u64> {
        match &*self.spec.read() {
            ProjectClockSpec::Stepped {
                stop_after_steps, ..
            } => *stop_after_steps,
            _ => None,
        }
    }

    /// The beat the project's continuous nodes follow on this clock's pace
    /// time while it runs free of the step barrier; behind the barrier each
    /// step is a tick.
    pub fn beat(&self) -> ProjectBeat {
        beat_of_a_published_clock(&self.published.read())
    }

    /// Run a scaled clock at `scale` from now on, publishing it to the
    /// project's helpers; its pace and project time carry on from where they stand,
    /// and a held project time stays held.
    ///
    /// Crossing 1× moves the clock behind the step barrier or out of it: above
    /// 1× it runs in steps of its `step_ns`, paced at the scale, and the next
    /// step waits for the project's step coordinator to open it.
    ///
    /// Refuses a real or stepped clock and a scale this runtime does not run,
    /// naming `project_id`.
    pub fn rescale(&self, project_id: &str, scale: f64) -> Result<ProjectClockReading> {
        self.rescale_when(project_id, scale, machine_monotonic_now_ns, || None)
    }

    /// [`Self::rescale`] at machine monotonic `machine_now_ns`.
    pub fn rescale_at(
        &self,
        project_id: &str,
        scale: f64,
        machine_now_ns: i64,
    ) -> Result<ProjectClockReading> {
        self.rescale_when(project_id, scale, || machine_now_ns, || None)
    }

    /// [`Self::rescale`], refused above 1× naming the node that
    /// `a_node_that_paces_its_own_callbacks` names, read while no node is
    /// admitted through [`Self::admit_unless_it_steps`].
    pub fn rescale_unless_a_node_holds_it_under_real_time(
        &self,
        project_id: &str,
        scale: f64,
        a_node_that_paces_its_own_callbacks: impl FnOnce() -> Option<String>,
    ) -> Result<ProjectClockReading> {
        self.rescale_when(
            project_id,
            scale,
            machine_monotonic_now_ns,
            a_node_that_paces_its_own_callbacks,
        )
    }

    /// Rescale at the machine time `machine_now_ns` reads, read under the published lock and
    /// after the board is marked, so no reader in this process or a helper can have read a
    /// later machine time against the scale it replaces.
    pub(crate) fn rescale_when(
        &self,
        project_id: &str,
        scale: f64,
        machine_now_ns: impl FnOnce() -> i64,
        a_node_that_paces_its_own_callbacks: impl FnOnce() -> Option<String>,
    ) -> Result<ProjectClockReading> {
        let mut spec = self.spec.write();
        let ProjectClockSpec::Scaled { step_ns, .. } = *spec else {
            return Err(Error::GraphError(format!(
                "the project `{project_id}` runs on a {} clock; only a scaled clock's scale \
                 changes",
                spec.mode_name()
            )));
        };
        let rescaled_spec = ProjectClockSpec::Scaled { scale, step_ns };
        refuse_a_project_clock_this_runtime_cannot_run(&rescaled_spec, project_id)?;
        if scale > 1.0
            && let Some(node_that_paces_its_own_callbacks) = a_node_that_paces_its_own_callbacks()
        {
            return Err(Error::GraphError(format!(
                "the project `{project_id}` cannot run its clock at {scale}×: above 1× the clock \
                 runs in steps every node runs on, and the node \
                 `{node_that_paces_its_own_callbacks}` paces itself (execution = manual)"
            )));
        }
        let rescaled = {
            let mut published = self.published.write();
            let machine_now_ns =
                self.machine_time_read_after_marking_the_board(&published, machine_now_ns);
            let mut step_barrier_position = self.step_barrier_position.lock();
            let pace_now_ns = pace_time_ns_on_a_published_clock(&published, machine_now_ns);
            let goes_behind_the_step_barrier = scale > 1.0;
            let rescaled = match (
                a_published_clock_runs_behind_the_step_barrier(&published),
                goes_behind_the_step_barrier,
            ) {
                (false, false) => ProjectClockBoardEntry {
                    base_ns: pace_now_ns,
                    anchor_ns: machine_now_ns,
                    scale_f64_bits: scale.to_bits(),
                    ..*published
                },
                (false, true) => {
                    let next_step = step_barrier_position.steps_opened;
                    ProjectClockBoardEntry {
                        base_ns: pace_now_ns
                            .saturating_sub(project_ns_of_steps(next_step, step_ns)),
                        anchor_ns: anchor_ns_pacing_the_step_to_open_at(
                            machine_now_ns,
                            next_step,
                            step_ns,
                            scale,
                        ),
                        step_index: next_step,
                        a_step_is_open: 0,
                        scale_f64_bits: scale.to_bits(),
                        ..*published
                    }
                }
                (true, true) => ProjectClockBoardEntry {
                    anchor_ns: anchor_ns_pacing_the_step_to_open_at(
                        machine_now_ns,
                        published.step_index,
                        step_ns,
                        scale,
                    ),
                    scale_f64_bits: scale.to_bits(),
                    ..*published
                },
                (true, false) => {
                    step_barrier_position.step_open_now = None;
                    ProjectClockBoardEntry {
                        base_ns: pace_now_ns,
                        anchor_ns: machine_now_ns,
                        a_step_is_open: 0,
                        scale_f64_bits: scale.to_bits(),
                        ..*published
                    }
                }
            };
            self.publish(&mut published, rescaled);
            self.runs_behind_the_step_barrier
                .store(goes_behind_the_step_barrier, Ordering::Release);
            *spec = rescaled_spec;
            rescaled
        };
        self.a_step_opened.notify_all();
        self.note_step_progress();
        Ok(project_clock_reading_of_a_published_clock(&rescaled))
    }

    /// The machine monotonic time at which this clock reaches pace time
    /// `pace_deadline_ns`, as it runs now; at or before `machine_now_ns`
    /// when it already has.
    pub fn machine_time_ns_reaching(&self, pace_deadline_ns: i64, machine_now_ns: i64) -> i64 {
        machine_time_ns_a_published_clock_reaches(
            &self.published.read(),
            pace_deadline_ns,
            machine_now_ns,
        )
    }

    /// Project time now, in nanoseconds. The machine clock is read under the published lock, so
    /// a hold, release or rescale landing meanwhile can never set the reading back.
    #[inline]
    pub fn now_ns(&self) -> i64 {
        let published = self.published.read();
        project_time_ns_on_a_published_clock(&published, machine_monotonic_now_ns())
    }

    /// Project time at machine monotonic `machine_now_ns`.
    pub fn project_time_ns_at(&self, machine_now_ns: i64) -> i64 {
        project_time_ns_on_a_published_clock(&self.published.read(), machine_now_ns)
    }

    /// Pace time now, in nanoseconds: what every node's scheduling runs on.
    pub fn pace_now_ns(&self) -> i64 {
        let published = self.published.read();
        pace_time_ns_on_a_published_clock(&published, machine_monotonic_now_ns())
    }

    /// Pace time at machine monotonic `machine_now_ns`.
    pub fn pace_time_ns_at(&self, machine_now_ns: i64) -> i64 {
        pace_time_ns_on_a_published_clock(&self.published.read(), machine_now_ns)
    }

    /// Which clock this is and where it stands.
    pub fn reading(&self) -> ProjectClockReading {
        project_clock_reading_of_a_published_clock(&self.published.read())
    }

    /// Whether this clock's project time is held where it stands.
    pub fn is_held(&self) -> bool {
        self.published.read().project_time_is_held()
    }

    /// Hold this clock's project time where it stands, and publish it held to the
    /// project's helpers: every node reads and stamps that time until
    /// [`Self::carry_on_from_where_it_was_held`], while its pace runs on, so
    /// every node keeps running and every step still opens. A real-time clock
    /// holds its project time while the machine's clock runs on.
    pub fn hold_where_it_stands(&self) {
        self.hold_where_it_stands_when(machine_monotonic_now_ns);
    }

    /// [`Self::hold_where_it_stands`] at machine monotonic `machine_now_ns`.
    pub fn hold_where_it_stands_at(&self, machine_now_ns: i64) {
        self.hold_where_it_stands_when(|| machine_now_ns);
    }

    /// Hold project time where it stands at the machine time `machine_now_ns` reads, read under
    /// the published lock and after the board is marked, so no reader in this process or a
    /// helper can have read a later project time first.
    pub(crate) fn hold_where_it_stands_when(&self, machine_now_ns: impl FnOnce() -> i64) {
        let mut published = self.published.write();
        if published.project_time_is_held() {
            return;
        }
        let machine_now_ns =
            self.machine_time_read_after_marking_the_board(&published, machine_now_ns);
        let held = ProjectClockBoardEntry {
            time_is_held: 1,
            held_at_project_ns: project_time_ns_on_a_published_clock(&published, machine_now_ns),
            ..*published
        };
        self.publish(&mut published, held);
    }

    /// Carry this clock's project time on from where it was held: from now it
    /// advances with the pace again, never jumping or running backwards, and
    /// runs behind the pace by the pace time that passed while it was held.
    pub fn carry_on_from_where_it_was_held(&self) {
        self.carry_on_from_where_it_was_held_when(machine_monotonic_now_ns);
    }

    /// [`Self::carry_on_from_where_it_was_held`] at machine monotonic `machine_now_ns`.
    pub fn carry_on_from_where_it_was_held_at(&self, machine_now_ns: i64) {
        self.carry_on_from_where_it_was_held_when(|| machine_now_ns);
    }

    /// Carry project time on from the machine time `machine_now_ns` reads, read under the
    /// published lock and after the board is marked, so no reader in this process or a helper
    /// can have read a later machine time against the held entry.
    fn carry_on_from_where_it_was_held_when(&self, machine_now_ns: impl FnOnce() -> i64) {
        let mut published = self.published.write();
        if !published.project_time_is_held() {
            return;
        }
        let machine_now_ns =
            self.machine_time_read_after_marking_the_board(&published, machine_now_ns);
        let pace_now_ns = pace_time_ns_on_a_published_clock(&published, machine_now_ns);
        let carried_on = ProjectClockBoardEntry {
            time_is_held: 0,
            held_at_project_ns: 0,
            project_ns_behind_the_pace: pace_now_ns.saturating_sub(published.held_at_project_ns),
            ..*published
        };
        self.publish(&mut published, carried_on);
    }

    /// The machine time `machine_now_ns` reads, read once the board marks `published` as about
    /// to be replaced, so every helper waits for the replacement taken at it rather than read a
    /// later machine time against `published`.
    fn machine_time_read_after_marking_the_board(
        &self,
        published: &ProjectClockBoardEntry,
        machine_now_ns: impl FnOnce() -> i64,
    ) -> i64 {
        if let Some(board) = &self.board_read_by_helpers {
            board.mark_about_to_be_replaced(*published);
        }
        machine_now_ns()
    }

    fn publish(&self, published: &mut ProjectClockBoardEntry, next: ProjectClockBoardEntry) {
        if let Some(board) = &self.board_read_by_helpers {
            board.publish(next);
        }
        *published = next;
    }

    /// The clock as its board carries it to the project's helpers.
    pub fn published(&self) -> ProjectClockBoardEntry {
        *self.published.read()
    }

    /// Whether this clock advances one step at a time behind the step
    /// barrier now: a stepped clock, or a scaled one faster than real time.
    pub fn runs_behind_the_step_barrier(&self) -> bool {
        self.runs_behind_the_step_barrier.load(Ordering::Acquire)
    }

    /// Open the step a clock behind the step barrier waits on: project time
    /// moves to it, the project's helpers read it off the board, and every
    /// runner waiting on a step wakes. Its steps from here on are paced from
    /// now. `None`, opening nothing, when the clock runs free of the barrier
    /// or a step is open already.
    pub fn open_the_waiting_step(&self) -> Option<u64> {
        self.open_the_waiting_step_at(machine_monotonic_now_ns())
    }

    /// [`Self::open_the_waiting_step`] at machine monotonic `machine_now_ns`.
    pub fn open_the_waiting_step_at(&self, machine_now_ns: i64) -> Option<u64> {
        let opened = {
            let mut published = self.published.write();
            if !a_published_clock_runs_behind_the_step_barrier(&published)
                || published.a_step_is_open != 0
            {
                return None;
            }
            let waiting_step = published.step_index;
            if let Some(pace) = pace_of_a_published_clocks_steps(&published) {
                published.anchor_ns = anchor_ns_pacing_the_step_to_open_at(
                    machine_now_ns,
                    waiting_step,
                    published.step_ns,
                    pace,
                );
            }
            published.a_step_is_open = 1;
            published.wave_open = 0;
            self.publish_and_note_the_open_step(&published);
            waiting_step
        };
        self.a_step_opened.notify_all();
        Some(opened)
    }

    /// Open the step after `step_index`, when `step_index` is the step open
    /// behind the barrier now; `false`, opening nothing, otherwise.
    ///
    /// A scaled clock that opens it later than its pace allows paces the
    /// steps after it from now, so it slows while the graph cannot keep up
    /// rather than catching up in a burst; a stepped clock keeps its pace from
    /// its first step.
    pub fn open_the_step_after(&self, step_index: u64) -> bool {
        self.open_the_step_after_at(step_index, machine_monotonic_now_ns())
    }

    /// [`Self::open_the_step_after`] at machine monotonic `machine_now_ns`.
    pub fn open_the_step_after_at(&self, step_index: u64, machine_now_ns: i64) -> bool {
        {
            let mut published = self.published.write();
            if !a_published_clock_runs_behind_the_step_barrier(&published)
                || published.a_step_is_open == 0
                || published.step_index != step_index
            {
                return false;
            }
            let next_step = step_index.saturating_add(1);
            if published.mode == PROJECT_CLOCK_BOARD_MODE_SCALED {
                let scale = f64::from_bits(published.scale_f64_bits);
                published.anchor_ns =
                    published
                        .anchor_ns
                        .max(anchor_ns_pacing_the_step_to_open_at(
                            machine_now_ns,
                            next_step,
                            published.step_ns,
                            scale,
                        ));
            }
            published.step_index = next_step;
            published.wave_open = 0;
            self.publish_and_note_the_open_step(&published);
        }
        self.a_step_opened.notify_all();
        true
    }

    fn publish_and_note_the_open_step(&self, published: &ProjectClockBoardEntry) {
        if let Some(board) = &self.board_read_by_helpers {
            board.publish(*published);
        }
        let mut step_barrier_position = self.step_barrier_position.lock();
        step_barrier_position.steps_opened = published.step_index.saturating_add(1);
        step_barrier_position.step_open_now = Some(published.step_index);
        step_barrier_position.wave_open = published.wave_open;
    }

    /// The step open behind the barrier now; `None` while none is, or the
    /// clock runs free of the barrier.
    pub fn step_open_behind_the_barrier(&self) -> Option<u64> {
        let published = self.published.read();
        (a_published_clock_runs_behind_the_step_barrier(&published)
            && published.a_step_is_open != 0)
            .then_some(published.step_index)
    }

    /// The machine monotonic time at which step `step_index` opens, no
    /// earlier, as the clock is paced now; `None` when its steps are unpaced
    /// or it runs free of the barrier.
    pub fn machine_time_ns_the_step_opens(&self, step_index: u64) -> Option<i64> {
        let published = self.published.read();
        let pace = pace_of_a_published_clocks_steps(&published)?;
        Some(
            published
                .anchor_ns
                .saturating_add(machine_ns_of_steps_paced_at(
                    step_index,
                    published.step_ns,
                    pace,
                )),
        )
    }

    /// The step open once one later than `after` is, waiting up to
    /// `longest_wait` for it; `None` when none opened in that time, or the
    /// clock runs free of the barrier. With `after` absent, any open step will
    /// do.
    pub fn wait_for_a_step_opened_after(
        &self,
        after: Option<u64>,
        longest_wait: Duration,
    ) -> Option<u64> {
        self.wait_for_a_step_opened_to_depth_after(after, || 0, longest_wait)
    }

    /// [`Self::wait_for_a_step_opened_after`] for a node that runs in each
    /// step, a continuous node or a reactive node following them, at the depth
    /// `depth` reads among those nodes: the step
    /// counts as open to it once the step's open wave reaches its depth. The
    /// depth is read again each time the wait wakes, so a depth set while the
    /// node waits holds it for the right wave.
    pub fn wait_for_a_step_opened_to_depth_after(
        &self,
        after: Option<u64>,
        depth: impl Fn() -> u32,
        longest_wait: Duration,
    ) -> Option<u64> {
        let mut step_barrier_position = self.step_barrier_position.lock();
        if step_barrier_position
            .holds_a_step_opened_after(after, depth())
            .is_none()
            && self.runs_behind_the_step_barrier()
        {
            let _ = self.a_step_opened.wait_while_for(
                &mut step_barrier_position,
                |step_barrier_position| {
                    step_barrier_position
                        .holds_a_step_opened_after(after, depth())
                        .is_none()
                        && self.runs_behind_the_step_barrier()
                },
                longest_wait,
            );
        }
        step_barrier_position.holds_a_step_opened_after(after, depth())
    }

    /// Open the waves of step `step_index` up to `wave`, so every continuous
    /// node no deeper than it may run in the step; `false`, opening nothing,
    /// when `step_index` is not the step open now. A wave once open stays open
    /// for the rest of its step.
    pub fn open_the_waves_of_the_step_to(&self, step_index: u64, wave: u32) -> bool {
        {
            let mut published = self.published.write();
            if !a_published_clock_runs_behind_the_step_barrier(&published)
                || published.a_step_is_open == 0
                || published.step_index != step_index
            {
                return false;
            }
            if published.wave_open >= wave {
                return true;
            }
            published.wave_open = wave;
            self.publish_and_note_the_open_step(&published);
        }
        self.a_step_opened.notify_all();
        true
    }

    /// Whether this clock runs behind the step barrier, waiting up to
    /// `longest_wait` for a rescale to move it there.
    pub fn wait_until_it_runs_behind_the_step_barrier(&self, longest_wait: Duration) -> bool {
        let mut step_barrier_position = self.step_barrier_position.lock();
        if !self.runs_behind_the_step_barrier() {
            let _ = self.a_step_opened.wait_while_for(
                &mut step_barrier_position,
                |_| !self.runs_behind_the_step_barrier(),
                longest_wait,
            );
        }
        self.runs_behind_the_step_barrier()
    }

    /// Run `admit` unless this clock runs behind the step barrier, so no
    /// rescale crosses above 1× between the check and `admit`; `false` when
    /// it does, admitting nothing.
    pub fn admit_unless_it_steps(&self, admit: impl FnOnce()) -> bool {
        let _no_rescale_meanwhile = self.spec.read();
        if self.runs_behind_the_step_barrier() {
            return false;
        }
        admit();
        true
    }

    /// Wake the step coordinator: a node's callback started or finished, or it
    /// finished a step.
    pub fn note_step_progress(&self) {
        self.step_progress_notes.note();
        if let Some(board) = &self.board_read_by_helpers {
            board
                .step_progress_wait()
                .wake_the_coordinator_if_it_waits();
        }
    }

    /// How many step-progress notes there have been, once there are more than
    /// `notes_seen`, a helper noted progress on its own board, or `longest_wait`
    /// passed.
    pub fn wait_for_step_progress_after(&self, notes_seen: u64, longest_wait: Duration) -> u64 {
        let Some(board) = &self.board_read_by_helpers else {
            return self
                .step_progress_notes
                .wait_for_a_note_after(notes_seen, longest_wait);
        };
        board
            .step_progress_wait()
            .wait_for_a_wake(longest_wait, || {
                self.step_progress_notes.notes() <= notes_seen
            });
        self.step_progress_notes.notes()
    }
}

/// The beat `published` names: 60/1 when it names none.
pub fn beat_of_a_published_clock(published: &ProjectClockBoardEntry) -> ProjectBeat {
    ProjectBeat::new(published.beat_frames, published.beat_per_seconds).unwrap_or_default()
}

/// The step `published` holds open to a continuous node at `depth`: `None`
/// before the step's open wave reaches that depth.
pub fn step_open_to_depth_on_a_published_clock(
    published: &ProjectClockBoardEntry,
    depth: u32,
) -> Option<u64> {
    project_clock_reading_of_a_published_clock(published)
        .step_index
        .filter(|_| published.wave_open >= depth)
}

/// Which clock `published` is and where it stands.
pub fn project_clock_reading_of_a_published_clock(
    published: &ProjectClockBoardEntry,
) -> ProjectClockReading {
    match published.mode {
        PROJECT_CLOCK_BOARD_MODE_SCALED => {
            let steps = a_published_clock_runs_behind_the_step_barrier(published);
            ProjectClockReading {
                mode: "scaled",
                scale: f64::from_bits(published.scale_f64_bits),
                step_ns: steps.then_some(published.step_ns),
                step_index: (steps && published.a_step_is_open != 0)
                    .then_some(published.step_index),
            }
        }
        PROJECT_CLOCK_BOARD_MODE_STEPPED => ProjectClockReading {
            mode: "stepped",
            scale: 1.0,
            step_ns: Some(published.step_ns),
            step_index: (published.a_step_is_open != 0).then_some(published.step_index),
        },
        _ => ProjectClockReading {
            mode: "real",
            scale: 1.0,
            step_ns: None,
            step_index: None,
        },
    }
}

/// The machine's monotonic time now, in nanoseconds: the epoch every project clock's pace runs in.
pub(crate) fn machine_monotonic_now_ns() -> i64 {
    MediaClock::now().as_nanos() as i64
}

/// Read project time with `read_project_time` over and over for 300 ms while another thread
/// changes the clock with `the_engine_changes_the_clock`, and assert no read is earlier than
/// the one before it, over enough reads to have raced the changes.
#[cfg(test)]
pub(crate) fn assert_project_time_never_steps_back_while(
    the_engine_changes_the_clock: impl Fn() + Sync,
    mut read_project_time: impl FnMut() -> i64,
) {
    let the_engine_changes_it = AtomicBool::new(true);
    let (first_step_back, reads_taken) = std::thread::scope(|scope| {
        scope.spawn(|| {
            while the_engine_changes_it.load(Ordering::Relaxed) {
                the_engine_changes_the_clock();
                // A helper waits out a marked board, so a change back to back with the next
                // could starve it of a steady read.
                std::thread::sleep(Duration::from_micros(20));
            }
        });
        let mut last_read = i64::MIN;
        let mut first_step_back = None;
        let mut reads_taken = 0;
        let reading_until = std::time::Instant::now() + Duration::from_millis(300);
        while first_step_back.is_none() && std::time::Instant::now() < reading_until {
            let read = read_project_time();
            if read < last_read {
                first_step_back = Some((last_read, read));
            }
            last_read = read;
            reads_taken += 1;
        }
        the_engine_changes_it.store(false, Ordering::Relaxed);
        (first_step_back, reads_taken)
    });

    assert_eq!(
        first_step_back, None,
        "project time stepped back (from, to)"
    );
    assert!(
        reads_taken > 100,
        "project time was read {reads_taken} times while the engine changed the clock, too few to \
         have raced a change"
    );
}

/// Project time now on `project_clock`, in nanoseconds; media time where no project clock is
/// reached yet.
pub(crate) fn project_time_now_ns_on(project_clock: Option<&ProjectClock>) -> i64 {
    project_clock.map_or_else(machine_monotonic_now_ns, ProjectClock::now_ns)
}

#[cfg(test)]
mod tests;
