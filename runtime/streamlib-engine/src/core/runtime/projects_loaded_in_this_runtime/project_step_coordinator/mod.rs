// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The step barrier of a project whose clock steps: one thread opens each step
//! and closes it once every node finished it and nothing written in it is
//! still in flight. A scaled clock is behind the barrier only while it runs
//! faster than real time. While the clock runs free, a real clock always, the
//! thread opens no step. It tells each reactive node which of its inbound links
//! follow the project's beat, again whenever the graph changes them, fails each
//! node with a graphics frame the GPU hangs on, and, on a clock that names a
//! node whose device frames drive its beat, publishes the tick of each frame
//! that node writes.

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::{Arc, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::RwLock;

use crate::core::context::{GpuContext, ProjectClock};
use crate::core::graph::Graph;
use crate::core::media_clock::MediaClock;
use crate::core::runtime::LoadedProjectInThisRuntime;
use crate::core::{Error, Result};

mod beat_inbound_links;
mod following_the_beat_source;
mod step_ledger;
mod the_barriers_part_of_the_graph;
mod the_lost_gpu;
mod waves;
use beat_inbound_links::{
    beat_inbound_links_to_tell_the_reactive_nodes, tell_the_reactive_nodes_their_beat_inbound_links,
};
use following_the_beat_source::FollowingTheBeatSource;
use step_ledger::StepLedgerLinkBaselines;
pub(crate) use step_ledger::StepLedgerReading;
#[cfg(test)]
use step_ledger::{StepLedgerEntryOfOneLink, StepLedgerEntryOfOneNode};
pub(crate) use the_barriers_part_of_the_graph::{
    BeatSourceResolution, OneTellingOfThePlacesOnTheBeatAtATime,
};
use the_barriers_part_of_the_graph::{
    HowTheProjectsClockRuns, TheBarriersNodesByHowTheyRun, TheBarriersPartOfTheGraph,
};
use the_lost_gpu::{GpuLost, no_step_opens_after, shut_the_project_down_for_the_lost_gpu};
use waves::{
    depths_of_the_continuous_nodes_and_their_followers, depths_to_tell_the_nodes_in_each_step,
    tell_the_nodes_their_depths_in_each_step,
};

/// Longest the coordinator waits for a node to note progress before it reads
/// the ledger again.
const STEP_COORDINATOR_LEDGER_RECHECK: Duration = Duration::from_millis(5);

/// Longest the coordinator waits for the project's nodes to start before it
/// looks for a stop or a failed node again.
const STEP_COORDINATOR_START_RECHECK: Duration = Duration::from_millis(100);

/// Longest the coordinator waits, while its clock runs free of the barrier, is
/// held, or a paced step is not due, before it looks at the clock and for a stop again.
const STEP_COORDINATOR_CLOCK_RECHECK: Duration = Duration::from_millis(50);

/// Tell each node of `graph` that runs in each step its depth, and each
/// reactive node which of its inbound links come from nodes that run in each
/// step, in `turn`, while `project_clock` runs behind the step barrier: the
/// depth first, so a node that follows the steps from here on waits at the
/// wave it was told. The clock's frame program compile point is told each
/// node's depth and the links too, as its collections follow them.
fn tell_the_nodes_their_places_in_each_step(
    graph: &RwLock<Graph>,
    turn: &OneTellingOfThePlacesOnTheBeatAtATime,
    project_clock: &ProjectClock,
) {
    turn.read_off_and_tell_while_the_clock_runs(
        project_clock,
        HowTheProjectsClockRuns::SteppingBehindTheBarrier,
        graph,
        |the_barriers_part, by_how_they_run| {
            let ThePlacesOnTheBeat {
                beat_inbound_links,
                depths,
            } = the_places_on_the_beat(the_barriers_part, &by_how_they_run);
            tell_the_nodes_their_depths_in_each_step(depths_to_tell_the_nodes_in_each_step(
                &by_how_they_run,
                &depths,
            ));
            project_clock
                .frame_program_compile_point()
                .tell_the_nodes_on_the_beat(the_barriers_part.with_the_depths_on_the_beat(depths));
            tell_the_reactive_nodes_their_beat_inbound_links(
                beat_inbound_links_to_tell_the_reactive_nodes(&by_how_they_run, beat_inbound_links),
                HowTheProjectsClockRuns::SteppingBehindTheBarrier,
            );
        },
    );
}

/// Tell each reactive node of `graph` which of its inbound links come from
/// nodes on the beat, each continuous node on the beat which come from nodes on
/// it or following it, and the clock's frame program compile point the depth
/// on the beat of each node on it and the links, in `turn`, while
/// `project_clock` runs free of the step barrier; the node its clock's beat
/// source names, as the graph holds it now. `None`, telling nothing, while the
/// clock runs behind the barrier.
pub(crate) fn tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock(
    graph: &RwLock<Graph>,
    turn: &OneTellingOfThePlacesOnTheBeatAtATime,
    project_clock: &ProjectClock,
) -> Option<BeatSourceResolution> {
    turn.read_off_and_tell_while_the_clock_runs(
        project_clock,
        HowTheProjectsClockRuns::RunningFree,
        graph,
        |the_barriers_part, by_how_they_run| {
            let ThePlacesOnTheBeat {
                beat_inbound_links,
                depths,
            } = the_places_on_the_beat(the_barriers_part, &by_how_they_run);
            project_clock
                .frame_program_compile_point()
                .tell_the_nodes_on_the_beat(the_barriers_part.with_the_depths_on_the_beat(depths));
            let links_waited_on = by_how_they_run.links_each_node_on_the_beat_waits_on(
                &beat_inbound_links,
                &the_barriers_part.links,
            );
            let mut links_to_tell = beat_inbound_links;
            links_to_tell.extend(links_waited_on);
            tell_the_reactive_nodes_their_beat_inbound_links(
                beat_inbound_links_to_tell_the_reactive_nodes(&by_how_they_run, links_to_tell),
                HowTheProjectsClockRuns::RunningFree,
            );
            the_barriers_part.beat_source.clone()
        },
    )
}

/// Where the nodes of the barrier's part of the graph stand on the beat.
struct ThePlacesOnTheBeat {
    /// Each reactive node's inbound links from nodes on the beat.
    beat_inbound_links: BTreeMap<String, Vec<String>>,
    /// Each node on the beat by its depth on it.
    depths: BTreeMap<String, u32>,
}

/// Where the nodes of `the_barriers_part` stand on the beat, by how they run
/// as `by_how_they_run` sorts them.
fn the_places_on_the_beat(
    the_barriers_part: &TheBarriersPartOfTheGraph,
    by_how_they_run: &TheBarriersNodesByHowTheyRun<'_>,
) -> ThePlacesOnTheBeat {
    let beat_inbound_links =
        by_how_they_run.beat_inbound_links_of_each_reactive_node(&the_barriers_part.links);
    let depths = depths_of_the_continuous_nodes_and_their_followers(
        &by_how_they_run.roots_of_the_beat,
        &beat_inbound_links,
        &the_barriers_part.links,
    );
    ThePlacesOnTheBeat {
        beat_inbound_links,
        depths,
    }
}

/// Note on `project_clock` the node its beat source names now, as `resolved`,
/// warning once each time it comes to name none whose frames can drive the beat.
fn note_the_node_the_beat_source_names(
    project_clock: &ProjectClock,
    resolved: BeatSourceResolution,
    resolved_before: &mut Option<BeatSourceResolution>,
) {
    if resolved_before.as_ref() == Some(&resolved) {
        return;
    }
    project_clock.note_the_node_its_beat_source_resolves_to(resolved.node_run_id());
    resolved.warn_when_it_drives_nothing();
    *resolved_before = Some(resolved);
}

/// The thread running the step barrier of one project, which on a clock that
/// runs free opens no step: it tells the reactive nodes their beat inbound
/// links and fails each node whose frame hangs on the GPU. Whatever the clock,
/// it has each completion value owed to a surface's readers signaled, and shuts
/// the project down once the GPU is lost, as every other project's coordinator
/// then does.
pub(crate) struct ProjectStepCoordinatorOfOneProject {
    stop_requested: crossbeam_channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for ProjectStepCoordinatorOfOneProject {
    fn drop(&mut self) {
        let _ = self.stop_requested.try_send(());
    }
}

impl ProjectStepCoordinatorOfOneProject {
    /// Start the step barrier of `project`, which runs `project_clock`.
    pub(crate) fn start(
        project: Weak<LoadedProjectInThisRuntime>,
        project_id: &str,
        project_clock: Arc<ProjectClock>,
        project_gpu: GpuContext,
    ) -> Result<Self> {
        let (stop_requested, stop_request_arrival) = crossbeam_channel::bounded::<()>(1);
        let thread = std::thread::Builder::new()
            .name(format!("project-steps-{project_id}"))
            .spawn(move || {
                run_the_step_barrier(
                    &project,
                    &project_clock,
                    &project_gpu,
                    &stop_request_arrival,
                )
            })
            .map_err(|spawn_failure| {
                Error::Runtime(format!(
                    "the step coordinator of the project `{project_id}` could not start: \
                     {spawn_failure}"
                ))
            })?;
        Ok(Self {
            stop_requested,
            thread: Some(thread),
        })
    }

    /// Stop opening steps and wait for the thread to end.
    pub(crate) fn stop(mut self) {
        let _ = self.stop_requested.try_send(());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the step coordinator thread panicked");
        }
    }
}

/// How the coordinator's watch over one open step ended.
enum OpenStepWatchOutcome {
    Closed,
    /// The clock left the barrier, or the step is no longer the one open.
    NoLongerOpen,
    StopTheCoordinator,
}

/// How opening a stepped project's next step ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NextStepOpening {
    Opened,
    /// The step asked after is no longer the one open.
    NotOpened,
    StopRequested,
    /// Reading the project's graphics frames failed, or one still ran past the
    /// longest a batch's submission may run: the GPU is taken for hung, and
    /// the project for failed, for the reason named.
    TheGpuFailed(String),
    /// The GPU is lost, in the words that name it.
    TheGpuIsLost(String),
}

/// Open the step after `step_index` once no node of the project has its
/// budget of graphics frames still running on the GPU, as
/// [`wait_while_a_node_is_at_its_graphics_budget`] waits.
pub(crate) fn open_the_step_after_once_no_node_is_at_its_graphics_budget(
    project_clock: &ProjectClock,
    project_gpu: &GpuContext,
    step_index: u64,
    reads_the_budget_again_every: Duration,
    stop_request_arrival: &crossbeam_channel::Receiver<()>,
) -> NextStepOpening {
    if let Some(not_opened) = wait_while_a_node_is_at_its_graphics_budget(
        project_gpu,
        reads_the_budget_again_every,
        stop_request_arrival,
    ) {
        return not_opened;
    }
    if project_clock.open_the_step_after(step_index) {
        NextStepOpening::Opened
    } else {
        NextStepOpening::NotOpened
    }
}

/// Open the step a clock that has come to run behind the step barrier waits
/// on once no node of the project has its budget of graphics frames still
/// running on the GPU, as [`wait_while_a_node_is_at_its_graphics_budget`]
/// waits: a scaled clock that comes to run faster than real time does so with
/// frames already on the GPU.
pub(crate) fn open_the_waiting_step_once_no_node_is_at_its_graphics_budget(
    project_clock: &ProjectClock,
    project_gpu: &GpuContext,
    reads_the_budget_again_every: Duration,
    stop_request_arrival: &crossbeam_channel::Receiver<()>,
) -> NextStepOpening {
    if let Some(not_opened) = wait_while_a_node_is_at_its_graphics_budget(
        project_gpu,
        reads_the_budget_again_every,
        stop_request_arrival,
    ) {
        return not_opened;
    }
    match project_clock.open_the_waiting_step() {
        Some(_) => NextStepOpening::Opened,
        None => NextStepOpening::NotOpened,
    }
}

/// Wait while a node of the project has its budget of graphics frames still
/// running on the GPU, reading again as soon as a frame holding one there
/// completes, and every `reads_the_budget_again_every` on this thread, so no
/// frame of a project behind the step barrier is dropped and nothing else
/// waits on the GPU for it, and having each completion value owed signaled.
/// `None` once no node is at its budget; otherwise why no step may open.
fn wait_while_a_node_is_at_its_graphics_budget(
    project_gpu: &GpuContext,
    reads_the_budget_again_every: Duration,
    stop_request_arrival: &crossbeam_channel::Receiver<()>,
) -> Option<NextStepOpening> {
    loop {
        if let Err(lost) = project_gpu.device().signal_every_completion_value_owed() {
            return Some(NextStepOpening::TheGpuIsLost(lost.to_string()));
        }
        let submission_it_waits_for = match project_gpu
            .graphics_frames_in_flight_budget()
            .a_frame_holding_a_node_at_its_budget(project_gpu)
        {
            Ok(None) => return None,
            Ok(Some(frame)) => frame.submission,
            Err(gpu_failure) => {
                return Some(no_step_opens_after(project_gpu, gpu_failure));
            }
        };
        let wait_on_the_stop_request = match submission_it_waits_for {
            Some(submission) => {
                if let Err(gpu_failure) = project_gpu
                    .device()
                    .wait_for_every_queue_submission_in_snapshot(
                        &submission,
                        reads_the_budget_again_every,
                    )
                {
                    return Some(no_step_opens_after(project_gpu, gpu_failure));
                }
                Duration::ZERO
            }
            None => reads_the_budget_again_every,
        };
        if !matches!(
            stop_request_arrival.recv_timeout(wait_on_the_stop_request),
            Err(crossbeam_channel::RecvTimeoutError::Timeout)
        ) {
            return Some(NextStepOpening::StopRequested);
        }
    }
}

/// Go on after `opening`, how opening `the_step` ended: `Break` where the
/// coordinator stops, having asked for the project's shutdown for frames that
/// failed on the GPU.
fn go_on_after_opening(
    the_step: std::fmt::Arguments<'_>,
    opening: NextStepOpening,
    ask_for_the_projects_shutdown: impl Fn(&str),
) -> std::result::Result<ControlFlow<()>, GpuLost> {
    match opening {
        NextStepOpening::Opened => {
            tracing::trace!("{the_step} opened");
            Ok(ControlFlow::Continue(()))
        }
        NextStepOpening::NotOpened => Ok(ControlFlow::Continue(())),
        NextStepOpening::StopRequested => Ok(ControlFlow::Break(())),
        NextStepOpening::TheGpuIsLost(lost) => Err(GpuLost::in_words(lost)),
        NextStepOpening::TheGpuFailed(gpu_failure) => {
            tracing::error!(
                "the step coordinator stops: the project's graphics work failed on the GPU: \
                 {gpu_failure}"
            );
            ask_for_the_projects_shutdown(&format!(
                "its graphics work failed on the GPU before {the_step} opened: {gpu_failure}"
            ));
            Ok(ControlFlow::Break(()))
        }
    }
}

/// Wait until the step after `step_index`, the one open, is due on the pace of
/// `project_clock`, having each completion value owed signaled meanwhile;
/// `Break` once a stop is requested.
fn wait_until_the_step_after_is_due(
    project_clock: &ProjectClock,
    project_gpu: &GpuContext,
    step_index: u64,
    stop_request_arrival: &crossbeam_channel::Receiver<()>,
) -> std::result::Result<ControlFlow<()>, GpuLost> {
    while project_clock.step_open_behind_the_barrier() == Some(step_index) {
        let Some(opens_at_ns) =
            project_clock.machine_time_ns_the_step_opens(step_index.saturating_add(1))
        else {
            break;
        };
        let machine_ns_to_go = opens_at_ns.saturating_sub(MediaClock::now().as_nanos() as i64);
        if machine_ns_to_go <= 0 {
            break;
        }
        project_gpu
            .device()
            .signal_every_completion_value_owed()
            .map_err(GpuLost::told_by)?;
        let wait =
            Duration::from_nanos(machine_ns_to_go as u64).min(STEP_COORDINATOR_CLOCK_RECHECK);
        if !matches!(
            stop_request_arrival.recv_timeout(wait),
            Err(crossbeam_channel::RecvTimeoutError::Timeout)
        ) {
            return Ok(ControlFlow::Break(()));
        }
    }
    Ok(ControlFlow::Continue(()))
}

/// Run the step barrier of `project` until a stop is requested or the project
/// is to end, shutting it down where the GPU is lost.
fn run_the_step_barrier(
    project: &Weak<LoadedProjectInThisRuntime>,
    project_clock: &ProjectClock,
    project_gpu: &GpuContext,
    stop_request_arrival: &crossbeam_channel::Receiver<()>,
) {
    if let Err(lost) =
        open_and_close_each_step(project, project_clock, project_gpu, stop_request_arrival)
    {
        shut_the_project_down_for_the_lost_gpu(project, &lost);
    }
}

/// Open and close each step of `project` while its clock runs behind the
/// barrier, and do what a free clock needs while it does not, until a stop is
/// requested, the project is to end, or the GPU is lost.
fn open_and_close_each_step(
    project: &Weak<LoadedProjectInThisRuntime>,
    project_clock: &ProjectClock,
    project_gpu: &GpuContext,
    stop_request_arrival: &crossbeam_channel::Receiver<()>,
) -> std::result::Result<(), GpuLost> {
    let a_stop_was_requested = || {
        !matches!(
            stop_request_arrival.try_recv(),
            Err(crossbeam_channel::TryRecvError::Empty)
        )
    };
    let ask_for_the_projects_shutdown = |reason: &str| {
        if let Some(project) = project.upgrade() {
            project.ask_for_this_projects_shutdown(reason);
        }
    };
    let mut baselines = StepLedgerLinkBaselines::default();
    let mut waits_for_every_node_to_start = project_clock.runs_behind_the_step_barrier();
    let mut following_the_beat_source = FollowingTheBeatSource::default();
    let mut beat_inbound_links_last_told_at: Option<Instant> = None;
    let mut beat_source_resolved_before: Option<BeatSourceResolution> = None;

    loop {
        if a_stop_was_requested() {
            return Ok(());
        }
        let Some(project_now) = project.upgrade() else {
            return Ok(());
        };
        let Some(step_index) = project_clock.step_open_behind_the_barrier() else {
            let runs_free = !project_clock.runs_behind_the_step_barrier();
            if runs_free
                && beat_inbound_links_last_told_at.is_none_or(|last_told_at| {
                    last_told_at.elapsed() >= STEP_COORDINATOR_CLOCK_RECHECK
                })
                && project_now
                    .compiler
                    .the_turn_of_each_telling_of_the_places_on_the_beat()
                    .lets_the_step_coordinator_tell_on_a_free_clock()
            {
                if let Some(resolved) =
                    tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock(
                        project_now.compiler.graph_lock(),
                        project_now
                            .compiler
                            .the_turn_of_each_telling_of_the_places_on_the_beat(),
                        project_clock,
                    )
                {
                    note_the_node_the_beat_source_names(
                        project_clock,
                        resolved,
                        &mut beat_source_resolved_before,
                    );
                }
                beat_inbound_links_last_told_at = Some(Instant::now());
            }
            project_gpu
                .device()
                .signal_every_completion_value_owed()
                .map_err(GpuLost::told_by)?;
            if runs_free {
                // No step opens behind the barrier to read the frames before.
                project_gpu
                    .graphics_frames_in_flight_budget()
                    .fail_each_node_with_a_frame_taken_for_hung(project_gpu);
            }
            let still_runs_free = if runs_free && project_clock.names_a_beat_source() {
                drop(project_now);
                following_the_beat_source
                    .follow_for_up_to(project_clock, STEP_COORDINATOR_CLOCK_RECHECK);
                !project_clock.runs_behind_the_step_barrier()
            } else {
                !project_clock
                    .wait_until_it_runs_behind_the_step_barrier(STEP_COORDINATOR_CLOCK_RECHECK)
            };
            if still_runs_free {
                waits_for_every_node_to_start = false;
                continue;
            }
            let Some(project_now) = project.upgrade() else {
                return Ok(());
            };
            let reading = project_now.step_ledger_reading();
            // Read after the ledger: a node the loss failed is no reason of its own.
            project_gpu
                .device()
                .refuse_where_it_is_lost()
                .map_err(GpuLost::told_by)?;
            if let Some(failed_node) = reading.a_failed_node() {
                ask_for_the_projects_shutdown(&format!(
                    "the node `{failed_node}` failed before the project's next step opened"
                ));
                return Ok(());
            }
            let the_project_runs = !waits_for_every_node_to_start
                || project_now
                    .observable_graph_readiness()
                    .wait_until_every_node_has_finished_setup(STEP_COORDINATOR_START_RECHECK);
            if the_project_runs {
                tell_the_nodes_their_places_in_each_step(
                    project_now.compiler.graph_lock(),
                    project_now
                        .compiler
                        .the_turn_of_each_telling_of_the_places_on_the_beat(),
                    project_clock,
                );
                baselines.follow_the_links_in(&project_now.step_ledger_reading());
                project_now
                    .move_input_values_before_the_next_step(project_clock, a_stop_was_requested);
                drop(project_now);
                let opening = open_the_waiting_step_once_no_node_is_at_its_graphics_budget(
                    project_clock,
                    project_gpu,
                    STEP_COORDINATOR_LEDGER_RECHECK,
                    stop_request_arrival,
                );
                if opening == NextStepOpening::Opened {
                    waits_for_every_node_to_start = false;
                }
                if go_on_after_opening(
                    format_args!("a waiting step"),
                    opening,
                    ask_for_the_projects_shutdown,
                )?
                .is_break()
                {
                    return Ok(());
                }
            }
            continue;
        };
        tell_the_nodes_their_places_in_each_step(
            project_now.compiler.graph_lock(),
            project_now
                .compiler
                .the_turn_of_each_telling_of_the_places_on_the_beat(),
            project_clock,
        );
        drop(project_now);

        match watch_the_open_step_until_it_closes(
            project,
            project_clock,
            project_gpu,
            step_index,
            &mut baselines,
            &a_stop_was_requested,
        )? {
            OpenStepWatchOutcome::StopTheCoordinator => return Ok(()),
            OpenStepWatchOutcome::NoLongerOpen => continue,
            OpenStepWatchOutcome::Closed => {}
        }
        tracing::trace!("step {step_index} closed");

        if let Some(stop_after_steps) = project_clock.steps_its_spec_stops_after()
            && step_index.saturating_add(1) >= stop_after_steps
        {
            ask_for_the_projects_shutdown(&format!(
                "its stepped clock stops after {} steps",
                step_index.saturating_add(1)
            ));
            return Ok(());
        }

        if wait_until_the_step_after_is_due(
            project_clock,
            project_gpu,
            step_index,
            stop_request_arrival,
        )?
        .is_break()
        {
            return Ok(());
        }
        if let Some(project_now) = project.upgrade() {
            project_now.move_input_values_before_the_next_step(project_clock, a_stop_was_requested);
        }
        let opening = open_the_step_after_once_no_node_is_at_its_graphics_budget(
            project_clock,
            project_gpu,
            step_index,
            STEP_COORDINATOR_LEDGER_RECHECK,
            stop_request_arrival,
        );
        if go_on_after_opening(
            format_args!("step {}", step_index.saturating_add(1)),
            opening,
            ask_for_the_projects_shutdown,
        )?
        .is_break()
        {
            return Ok(());
        }
    }
}

/// Read the ledger until step `step_index` closes on two equal readings in a
/// row, a node fails, or the step is no longer the one open, opening the
/// step's next wave each time two equal readings in a row let it open, and
/// having each completion value owed signaled, which a node may hold the step
/// open for, or until the GPU is lost.
fn watch_the_open_step_until_it_closes(
    project: &Weak<LoadedProjectInThisRuntime>,
    project_clock: &ProjectClock,
    project_gpu: &GpuContext,
    step_index: u64,
    baselines: &mut StepLedgerLinkBaselines,
    a_stop_was_requested: &impl Fn() -> bool,
) -> std::result::Result<OpenStepWatchOutcome, GpuLost> {
    let mut progress_notes_seen = 0;
    let mut wave_opened = 0;
    let mut previous_reading: Option<StepLedgerReading> = None;
    loop {
        if a_stop_was_requested() {
            return Ok(OpenStepWatchOutcome::StopTheCoordinator);
        }
        if project_clock.step_open_behind_the_barrier() != Some(step_index) {
            return Ok(OpenStepWatchOutcome::NoLongerOpen);
        }
        let Some(project_now) = project.upgrade() else {
            return Ok(OpenStepWatchOutcome::StopTheCoordinator);
        };
        let reading = project_now.step_ledger_reading();
        // Read after the ledger: a node the loss failed is no reason of its own.
        project_gpu
            .device()
            .signal_every_completion_value_owed()
            .map_err(GpuLost::told_by)?;
        if let Some(failed_node) = reading.a_failed_node() {
            project_now.ask_for_this_projects_shutdown(&format!(
                "the node `{failed_node}` failed while step {step_index} was open"
            ));
            return Ok(OpenStepWatchOutcome::StopTheCoordinator);
        }
        drop(project_now);
        baselines.follow_the_links_in(&reading);
        project_clock
            .frame_program_compile_point()
            .compile_each_collection_the_rest_of_whose_members_finished_the_step(|node_run_id| {
                reading.has_finished_the_step(node_run_id, step_index)
            });
        let closes = reading.lets_the_step_close(step_index, baselines);
        let wave_to_open = (!closes)
            .then(|| reading.wave_that_may_open(step_index, baselines))
            .flatten()
            .filter(|wave| *wave > wave_opened);
        let settled = closes || wave_to_open.is_some();
        if settled && previous_reading.as_ref() == Some(&reading) {
            let Some(wave) = wave_to_open else {
                return Ok(OpenStepWatchOutcome::Closed);
            };
            if !project_clock.open_the_waves_of_the_step_to(step_index, wave) {
                return Ok(OpenStepWatchOutcome::NoLongerOpen);
            }
            wave_opened = wave;
            previous_reading = None;
            continue;
        }
        previous_reading = settled.then_some(reading);
        if !settled {
            progress_notes_seen = project_clock
                .wait_for_step_progress_after(progress_notes_seen, STEP_COORDINATOR_LEDGER_RECHECK);
        }
    }
}

#[cfg(test)]
mod tests;
