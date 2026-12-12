// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each project's serial queue of project actions: an action runs after the
//! project's earlier ones, one at a time, on a worker the engine's tokio
//! runtime spawns, while other projects' queues run beside it; and the actions
//! the engine holds, every queued and running one and the last finished ones
//! of each project.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use parking_lot::Mutex;

use crate::core::runtime::projects_and_their_venv::project_venv_sync_progress::ProjectVenvSyncProgress;
use crate::core::runtime::{
    OpenProjectListingState, ProjectLocation, Runner, is_the_machines_shutdown_requested,
};
use crate::core::{Error, Result};

/// How many finished project actions of one project the engine holds; an
/// older one is answered as no longer held.
pub const FINISHED_PROJECT_ACTIONS_HELD_PER_PROJECT: usize = 64;

/// What a project action does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectLifecycleActionKind {
    /// Opens a project: reads its graph documents, makes its venv, and loads each stream
    /// running.
    Open,
    /// Re-loads graph documents of an open project, each stream running.
    Load,
    /// Closes a project: unloads every stream of it and records each closed, deleting
    /// nothing.
    Close,
    /// Unloads every stream of a project and forgets every record of it.
    Remove,
    /// Unloads and forgets every stream of a project as `Remove` does, then moves its folder
    /// to the Trash.
    Delete,
    /// Re-loads, at the runtime's start, a project's streams that are not closed, holding
    /// each failed one from its document.
    ReloadAtStart,
    /// Makes a project's venv current with what it holds now, touching no stream.
    MakeTheVenvCurrent,
}

impl ProjectLifecycleActionKind {
    /// The kind as the local API spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Load => "load",
            Self::Close => "close",
            Self::Remove => "remove",
            Self::Delete => "delete",
            Self::ReloadAtStart => "reload_at_start",
            Self::MakeTheVenvCurrent => "make_venv_current",
        }
    }

    /// Whether the action unloads the streams it works on, so a listing shows
    /// them closing rather than preparing.
    pub fn unloads_its_comps(self) -> bool {
        matches!(self, Self::Close | Self::Remove | Self::Delete)
    }

    /// Whether the action works on its project's streams, so a listing shows
    /// them under it while it is under way.
    pub fn works_on_its_projects_comps(self) -> bool {
        !matches!(self, Self::MakeTheVenvCurrent)
    }
}

/// Where a project action is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectLifecycleActionState {
    /// Waiting behind the project's earlier actions.
    Queued,
    /// Running one of its steps.
    InProgress,
    /// Finished; each stream it took in is running or failed.
    Done,
    /// Ended without taking in the project, for `failed_because`.
    Failed,
    /// Ended early by `cancel_project_action`: dropped from its queue, or stopped
    /// at the step it was on.
    Canceled,
}

impl ProjectLifecycleActionState {
    /// The state as the local API spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::InProgress => "in_progress",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
        }
    }

    /// Whether the action has finished, done, failed or canceled.
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Canceled)
    }
}

/// The step a running project action is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectLifecycleActionStep {
    /// Making the project's `.venv` with the runtime's uv.
    MakingTheVenv,
    /// Reading the project's file and each stream asset's graph document.
    ReadingTheGraphDocuments,
    /// Loading and starting the streams the graph documents hold.
    Starting,
    /// Unloading the streams it works on.
    Unloading,
}

impl ProjectLifecycleActionStep {
    /// The step as the local API spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MakingTheVenv => "making_the_venv",
            Self::ReadingTheGraphDocuments => "reading_the_graph_documents",
            Self::Starting => "starting",
            Self::Unloading => "unloading",
        }
    }
}

/// One stream a project action works on: each its project's graph documents hold, then how
/// each ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompOfAProjectAction {
    /// The stream's id.
    pub project_id: String,
    /// The label the stream is shown under.
    pub display_name: String,
    /// Where the stream's code lives; `None` for a stream no record of this runtime locates.
    pub project_location: Option<ProjectLocation>,
    /// `None` until the action took the stream in; then the state it left it in.
    pub state: Option<OpenProjectListingState>,
}

/// One project action of a project, as [`Runner::describe_project_action`]
/// answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLifecycleAction {
    /// The action's id, `<runtime_id>-<n>`, never repeated across the
    /// runtime's restarts.
    pub action_id: String,
    /// The project the action works on, symlinks resolved when it exists.
    pub project_directory: PathBuf,
    /// What the action does.
    pub kind: ProjectLifecycleActionKind,
    /// Where it is in its life.
    pub state: ProjectLifecycleActionState,
    /// The step it is on while it runs.
    pub step: Option<ProjectLifecycleActionStep>,
    /// What its latest `uv sync` of the project's `.venv` has done, kept once the sync ends;
    /// `None` until it syncs.
    pub venv_sync: Option<ProjectVenvSyncProgress>,
    /// The streams it works on, once its project's graph documents named them.
    pub streams: Vec<CompOfAProjectAction>,
    /// Why it failed; `None` unless it did.
    pub failed_because: Option<String>,
}

/// A project action queued on its project's queue: its id, which
/// [`Runner::describe_project_action`] follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectActionQueued {
    /// The action's id.
    pub action_id: String,
    /// The project whose queue holds it.
    pub project_directory: PathBuf,
}

/// The project action working on a stream a listing shows `preparing`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectActionWorkingOnAComp {
    /// The action's id.
    pub action_id: String,
    /// The step it is on; `None` while it waits in its queue.
    pub step: Option<ProjectLifecycleActionStep>,
}

/// An action's body, run by its project's worker once the actions ahead of it
/// have finished.
type QueuedProjectActionBody = Box<dyn FnOnce(&Runner) + Send + 'static>;

/// An action's id and the body its project's worker runs for it.
struct QueuedProjectActionAndItsBody {
    action_id: String,
    body: QueuedProjectActionBody,
}

/// One project's actions waiting their turn; a project holds one only while
/// its worker runs.
#[derive(Default)]
struct ProjectProjectActionQueue {
    actions_waiting: VecDeque<QueuedProjectActionAndItsBody>,
}

/// The actions the engine holds by id, each project's finished ones oldest
/// first, so the oldest past the limit is let go, and the running ones whose
/// cancel was asked for.
#[derive(Default)]
struct ProjectActionsHeld {
    by_action_id: HashMap<String, ProjectLifecycleAction>,
    finished_action_ids_of_each_project: HashMap<PathBuf, VecDeque<String>>,
    running_action_ids_whose_cancel_is_asked: HashSet<String>,
}

/// What a cancel did to the action it named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProjectActionCancelOutcome {
    /// The action was waiting in its queue: it is dropped and finished
    /// canceled, never having run.
    DroppedFromItsQueue(ProjectLifecycleAction),
    /// The action is running: it stops at its current step, finishing
    /// canceled.
    AskedOfTheRunningAction(ProjectLifecycleAction),
}

/// How many changed action ids a listener may fall behind by before it is told it lagged.
const PROJECT_ACTION_CHANGE_ANNOUNCEMENTS_HELD: usize = 1024;

/// The id of each held action as it is queued or changes, sent to every listener.
struct ProjectActionChangeAnnouncements {
    changed_action_ids: tokio::sync::broadcast::Sender<String>,
}

impl Default for ProjectActionChangeAnnouncements {
    fn default() -> Self {
        Self {
            changed_action_ids: tokio::sync::broadcast::Sender::new(
                PROJECT_ACTION_CHANGE_ANNOUNCEMENTS_HELD,
            ),
        }
    }
}

/// Every project's project action queue and the actions the engine holds.
#[derive(Default)]
pub(crate) struct ProjectActionQueueOfEachProject {
    project_action_queue_of_each_project: Mutex<HashMap<PathBuf, ProjectProjectActionQueue>>,
    project_actions_held: Mutex<ProjectActionsHeld>,
    project_actions_queued_by_this_runtime: AtomicU64,
    runner_the_workers_run_actions_on: OnceLock<Weak<Runner>>,
    project_action_change_announcements: ProjectActionChangeAnnouncements,
}

impl ProjectActionQueueOfEachProject {
    /// Receive the id of each held action as it is queued or changes from now on.
    pub(crate) fn listen_for_each_project_action_change(
        &self,
    ) -> tokio::sync::broadcast::Receiver<String> {
        self.project_action_change_announcements
            .changed_action_ids
            .subscribe()
    }

    /// Tell every listener the held action `action_id` was queued or changed.
    fn announce_the_change_of(&self, action_id: &str) {
        let _no_listener_is_fine = self
            .project_action_change_announcements
            .changed_action_ids
            .send(action_id.to_string());
    }

    /// Hand the queues the runner their workers run each action's body on.
    pub(crate) fn run_every_action_on(&self, runner: Weak<Runner>) {
        let _ = self.runner_the_workers_run_actions_on.set(runner);
    }

    /// The runner the workers run each action's body on, once the queues were handed it.
    pub(crate) fn the_runner_actions_run_on(&self) -> Option<Weak<Runner>> {
        self.runner_the_workers_run_actions_on.get().cloned()
    }

    /// The next action id of the runtime `runtime_id`.
    pub(crate) fn next_action_id(&self, runtime_id: &str) -> String {
        let action_number = self
            .project_actions_queued_by_this_runtime
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        format!("{runtime_id}-{action_number}")
    }

    /// Hold `action` as queued, and run `body` once the actions of its
    /// project queued before it have finished; the project's worker is
    /// spawned on `tokio_handle` when none runs.
    pub(crate) fn queue_the_project_action(
        &self,
        action: ProjectLifecycleAction,
        body: QueuedProjectActionBody,
        tokio_handle: &tokio::runtime::Handle,
    ) -> ProjectActionQueued {
        let queued = ProjectActionQueued {
            action_id: action.action_id.clone(),
            project_directory: action.project_directory.clone(),
        };
        self.project_actions_held
            .lock()
            .by_action_id
            .insert(action.action_id.clone(), action);
        self.announce_the_change_of(&queued.action_id);
        let a_worker_is_to_be_spawned = {
            let mut queues = self.project_action_queue_of_each_project.lock();
            let no_worker_runs = !queues.contains_key(&queued.project_directory);
            queues
                .entry(queued.project_directory.clone())
                .or_default()
                .actions_waiting
                .push_back(QueuedProjectActionAndItsBody {
                    action_id: queued.action_id.clone(),
                    body,
                });
            no_worker_runs
        };
        if a_worker_is_to_be_spawned {
            self.spawn_the_worker_of(queued.project_directory.clone(), tokio_handle);
        }
        queued
    }

    /// Spawn the worker that runs `project_directory`'s queued actions one at
    /// a time until its queue is empty, then lets the queue go. The runner is
    /// held only while an action's body runs, so the engine is never let go on
    /// the async worker. An action whose body panics is recorded failed.
    fn spawn_the_worker_of(
        &self,
        project_directory: PathBuf,
        tokio_handle: &tokio::runtime::Handle,
    ) {
        let Some(runner_the_workers_run_actions_on) =
            self.runner_the_workers_run_actions_on.get().cloned()
        else {
            let never_run = self
                .project_action_queue_of_each_project
                .lock()
                .remove(&project_directory)
                .map(|queue| queue.actions_waiting)
                .unwrap_or_default();
            for queued in never_run {
                self.record_failed(
                    &queued.action_id,
                    "it was queued on a runtime that runs no project action".to_string(),
                );
            }
            return;
        };
        tokio_handle.spawn(async move {
            loop {
                let Some(runner) = runner_the_workers_run_actions_on.upgrade() else {
                    return;
                };
                let next_body = {
                    let queue_of_each_project =
                        &runner.project_actions.project_action_queue_of_each_project;
                    let mut queues = queue_of_each_project
                        .project_action_queue_of_each_project
                        .lock();
                    let next_body = queues
                        .get_mut(&project_directory)
                        .and_then(|queue| queue.actions_waiting.pop_front());
                    if next_body.is_none() {
                        queues.remove(&project_directory);
                    }
                    next_body
                };
                let Some(QueuedProjectActionAndItsBody { action_id, body }) = next_body else {
                    tokio::task::spawn_blocking(move || drop(runner));
                    return;
                };
                let runner_of_the_body = Arc::clone(&runner);
                if tokio::task::spawn_blocking(move || body(&runner_of_the_body))
                    .await
                    .is_err()
                {
                    tracing::error!(
                        "the project action {action_id} of {} panicked; the project's next action runs",
                        project_directory.display()
                    );
                    runner
                        .project_actions
                        .project_action_queue_of_each_project
                        .record_failed(&action_id, "the action panicked".to_string());
                }
                tokio::task::spawn_blocking(move || drop(runner));
            }
        });
    }

    /// Change the held action `action_id` with `change`; an action that
    /// finishes takes its place among its project's finished ones, the oldest
    /// past [`FINISHED_PROJECT_ACTIONS_HELD_PER_PROJECT`] let go.
    pub(crate) fn change_the_held_project_action(
        &self,
        action_id: &str,
        change: impl FnOnce(&mut ProjectLifecycleAction),
    ) {
        if self.change_the_held_project_action_unannounced(action_id, change) {
            self.announce_the_change_of(action_id);
        }
    }

    /// [`Self::change_the_held_project_action`] without telling any listener; answers whether
    /// the engine held the action.
    fn change_the_held_project_action_unannounced(
        &self,
        action_id: &str,
        change: impl FnOnce(&mut ProjectLifecycleAction),
    ) -> bool {
        let mut held = self.project_actions_held.lock();
        let ProjectActionsHeld {
            by_action_id,
            finished_action_ids_of_each_project,
            running_action_ids_whose_cancel_is_asked,
        } = &mut *held;
        let Some(action) = by_action_id.get_mut(action_id) else {
            return false;
        };
        let it_had_finished = action.state.is_finished();
        change(action);
        if it_had_finished || !action.state.is_finished() {
            return true;
        }
        running_action_ids_whose_cancel_is_asked.remove(action_id);
        let finished_action_ids = finished_action_ids_of_each_project
            .entry(action.project_directory.clone())
            .or_default();
        finished_action_ids.push_back(action_id.to_string());
        while finished_action_ids.len() > FINISHED_PROJECT_ACTIONS_HELD_PER_PROJECT {
            if let Some(let_go) = finished_action_ids.pop_front() {
                by_action_id.remove(&let_go);
            }
        }
        true
    }

    /// Cancel the action `action_id`: one waiting in its queue is dropped and
    /// finished canceled; a running one is asked to stop at its current step
    /// once `refuse_the_cancel_of_a_running_action` lets it through. Refused
    /// for an action the engine does not hold or that has finished.
    pub(crate) fn cancel_the_project_action(
        &self,
        action_id: &str,
        refuse_the_cancel_of_a_running_action: impl FnOnce(&ProjectLifecycleAction) -> Result<()>,
    ) -> Result<ProjectActionCancelOutcome> {
        let mut queues = self.project_action_queue_of_each_project.lock();
        let dropped_from_its_queue = queues.values_mut().any(|queue| {
            let waiting_before = queue.actions_waiting.len();
            queue
                .actions_waiting
                .retain(|waiting| waiting.action_id != action_id);
            queue.actions_waiting.len() != waiting_before
        });
        if dropped_from_its_queue {
            drop(queues);
            self.change_the_held_project_action(action_id, |action| {
                action.state = ProjectLifecycleActionState::Canceled;
                action.step = None;
            });
            return self
                .held_project_action(action_id)
                .map(ProjectActionCancelOutcome::DroppedFromItsQueue)
                .ok_or_else(|| a_project_action_not_held(action_id));
        }
        let mut held = self.project_actions_held.lock();
        drop(queues);
        let action = held
            .by_action_id
            .get_mut(action_id)
            .ok_or_else(|| a_project_action_not_held(action_id))?;
        if action.state.is_finished() {
            return Err(Error::Configuration(format!(
                "the project action `{action_id}` is already {}, so there is nothing to cancel",
                action.state.as_str()
            )));
        }
        // Out of its queue, the worker has taken it, whether or not its body has marked it begun.
        action.state = ProjectLifecycleActionState::InProgress;
        let action = action.clone();
        refuse_the_cancel_of_a_running_action(&action)?;
        held.running_action_ids_whose_cancel_is_asked
            .insert(action_id.to_string());
        drop(held);
        self.announce_the_change_of(action_id);
        Ok(ProjectActionCancelOutcome::AskedOfTheRunningAction(action))
    }

    /// Whether the cancel of the running action `action_id` was asked for.
    fn is_the_cancel_of_the_running_action_asked(&self, action_id: &str) -> bool {
        self.project_actions_held
            .lock()
            .running_action_ids_whose_cancel_is_asked
            .contains(action_id)
    }

    /// Record the held action `action_id` failed for `failed_because`.
    fn record_failed(&self, action_id: &str, failed_because: String) {
        self.change_the_held_project_action(action_id, |action| {
            action.state = ProjectLifecycleActionState::Failed;
            action.step = None;
            action.failed_because = Some(failed_because);
        });
    }

    /// The held action `action_id`, `None` when the engine never held it or
    /// let it go.
    pub(crate) fn held_project_action(&self, action_id: &str) -> Option<ProjectLifecycleAction> {
        self.project_actions_held
            .lock()
            .by_action_id
            .get(action_id)
            .cloned()
    }

    /// Every queued or running action, the earliest queued first.
    pub(crate) fn actions_under_way(&self) -> Vec<ProjectLifecycleAction> {
        let mut under_way: Vec<ProjectLifecycleAction> = self
            .project_actions_held
            .lock()
            .by_action_id
            .values()
            .filter(|action| !action.state.is_finished())
            .cloned()
            .collect();
        under_way.sort_by_key(|action| the_number_of_the_action(&action.action_id));
        under_way
    }
}

/// The refusal of a call naming the action `action_id`, which the engine never
/// held or has let go.
pub(crate) fn a_project_action_not_held(action_id: &str) -> Error {
    Error::Configuration(format!(
        "the project action `{action_id}` is not held: this runtime never queued it, or it is \
         older than the last {FINISHED_PROJECT_ACTIONS_HELD_PER_PROJECT} finished actions of its \
         project; its records stay in the project's log"
    ))
}

/// The `<n>` of an action id `<runtime_id>-<n>`, so actions sort in the order
/// they were queued.
fn the_number_of_the_action(action_id: &str) -> u64 {
    action_id
        .rsplit_once('-')
        .and_then(|(_, action_number)| action_number.parse().ok())
        .unwrap_or(u64::MAX)
}

/// How a running project action reports its step and the streams its project's graph documents
/// named, so a listing shows them while it runs, and learns that its cancel was
/// asked for.
pub(crate) struct ProjectActionProgress<'runner> {
    pub(crate) queue_of_each_project: &'runner ProjectActionQueueOfEachProject,
    pub(crate) action_id: String,
    its_cancel_was_seen: AtomicBool,
}

impl<'runner> ProjectActionProgress<'runner> {
    /// The progress of the action `action_id`, held by `queue_of_each_project`.
    pub(crate) fn of_the_project_action(
        queue_of_each_project: &'runner ProjectActionQueueOfEachProject,
        action_id: &str,
    ) -> Self {
        Self {
            queue_of_each_project,
            action_id: action_id.to_string(),
            its_cancel_was_seen: AtomicBool::new(false),
        }
    }

    /// Whether the action's cancel was asked for; once it was, the action
    /// finishes canceled.
    pub(crate) fn is_cancelled(&self) -> bool {
        let its_cancel_is_asked = self
            .queue_of_each_project
            .is_the_cancel_of_the_running_action_asked(&self.action_id);
        if its_cancel_is_asked {
            self.its_cancel_was_seen.store(true, Ordering::Relaxed);
        }
        its_cancel_is_asked
    }

    /// Whether the step the action is on is to stop now: the machine is
    /// shutting down, or the action's cancel was asked for.
    pub(crate) fn is_interrupted(&self) -> bool {
        is_the_machines_shutdown_requested() || self.is_cancelled()
    }

    /// Whether the action saw its cancel, so it finishes canceled.
    pub(crate) fn saw_its_cancel(&self) -> bool {
        self.its_cancel_was_seen.load(Ordering::Relaxed)
    }

    /// The action is on `step`.
    pub(crate) fn is_on(&self, step: ProjectLifecycleActionStep) {
        self.queue_of_each_project
            .change_the_held_project_action(&self.action_id, |action| {
                action.step = Some(step);
            });
    }

    /// The action has left its queue and runs.
    pub(crate) fn has_begun(&self) {
        self.queue_of_each_project
            .change_the_held_project_action(&self.action_id, |action| {
                action.state = ProjectLifecycleActionState::InProgress;
            });
    }

    /// Finish the action: done, each of its streams named in `projects_once_done`
    /// given the state it ended in; or failed for why; or canceled, once it
    /// saw its cancel, with the states of the streams it reached.
    pub(crate) fn finish(
        &self,
        projects_once_done: std::result::Result<Vec<(String, OpenProjectListingState)>, String>,
    ) {
        let saw_its_cancel = self.saw_its_cancel();
        self.queue_of_each_project
            .change_the_held_project_action(&self.action_id, |action| {
                action.step = None;
                match (projects_once_done, saw_its_cancel) {
                    (Ok(projects_reached), true) => {
                        action.state = ProjectLifecycleActionState::Canceled;
                        give_each_project_the_state_it_ended_in(action, projects_reached);
                    }
                    (Err(_), true) => action.state = ProjectLifecycleActionState::Canceled,
                    (Ok(projects_once_done), false) => {
                        action.state = ProjectLifecycleActionState::Done;
                        give_each_project_the_state_it_ended_in(action, projects_once_done);
                    }
                    (Err(failed_because), false) => {
                        action.state = ProjectLifecycleActionState::Failed;
                        action.failed_because = Some(failed_because);
                    }
                }
            });
    }

    /// A report of the action's next `uv sync`, which takes in each line of uv's standard
    /// error on the thread that reads it.
    pub(crate) fn report_of_the_next_venv_sync(&self) -> ProjectActionVenvSyncReport {
        ProjectActionVenvSyncReport {
            runner_holding_the_action: self
                .queue_of_each_project
                .runner_the_workers_run_actions_on
                .get()
                .cloned()
                .unwrap_or_default(),
            action_id: self.action_id.clone(),
            venv_sync_so_far: ProjectVenvSyncProgress::default(),
        }
    }

    /// The project's graph documents named `streams`, which it takes in next.
    pub(crate) fn works_on(&self, streams: Vec<CompOfAProjectAction>) {
        self.queue_of_each_project
            .change_the_held_project_action(&self.action_id, |action| {
                action.streams = streams;
            });
    }
}

/// One `uv sync` of a running action's project, held as the action's `venv_sync` from the
/// first line uv writes.
pub(crate) struct ProjectActionVenvSyncReport {
    runner_holding_the_action: Weak<Runner>,
    action_id: String,
    venv_sync_so_far: ProjectVenvSyncProgress,
}

impl ProjectActionVenvSyncReport {
    /// Take in one line of uv's standard error, holding the action's `venv_sync` anew when the
    /// line changed it.
    pub(crate) fn take_in_a_uv_standard_error_line(&mut self, uv_standard_error_line: &str) {
        if !self
            .venv_sync_so_far
            .take_in_a_uv_standard_error_line(uv_standard_error_line)
        {
            return;
        }
        self.hold_the_venv_sync_so_far();
    }

    /// Hold the sync so far as the action's `venv_sync`.
    pub(crate) fn hold_the_venv_sync_so_far(&self) {
        let Some(runner) = self.runner_holding_the_action.upgrade() else {
            return;
        };
        let venv_sync = self.venv_sync_so_far.clone();
        runner
            .project_actions
            .project_action_queue_of_each_project
            .change_the_held_project_action(&self.action_id, |action| {
                action.venv_sync = Some(venv_sync);
            });
    }
}

/// Give each stream of `action` named in `projects_once_ended` the state it
/// ended in.
fn give_each_project_the_state_it_ended_in(
    action: &mut ProjectLifecycleAction,
    projects_once_ended: Vec<(String, OpenProjectListingState)>,
) {
    for (project_id, state) in projects_once_ended {
        if let Some(stream) = action
            .streams
            .iter_mut()
            .find(|stream| stream.project_id == project_id)
        {
            stream.state = Some(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn an_action_of(project_directory: &str, action_id: &str) -> ProjectLifecycleAction {
        ProjectLifecycleAction {
            action_id: action_id.to_string(),
            project_directory: PathBuf::from(project_directory),
            kind: ProjectLifecycleActionKind::Load,
            state: ProjectLifecycleActionState::Queued,
            step: None,
            venv_sync: None,
            streams: Vec::new(),
            failed_because: None,
        }
    }

    #[test]
    fn the_oldest_finished_action_past_the_limit_is_let_go_and_one_under_way_never_is() {
        let queue_of_each_project = ProjectActionQueueOfEachProject::default();
        let mut held = queue_of_each_project.project_actions_held.lock();
        for action_number in 1..=FINISHED_PROJECT_ACTIONS_HELD_PER_PROJECT + 2 {
            let action_id = format!("R-{action_number}");
            held.by_action_id
                .insert(action_id.clone(), an_action_of("/srv/desk", &action_id));
        }
        drop(held);

        for action_number in 1..=FINISHED_PROJECT_ACTIONS_HELD_PER_PROJECT + 1 {
            queue_of_each_project.change_the_held_project_action(
                &format!("R-{action_number}"),
                |action| {
                    action.state = ProjectLifecycleActionState::Done;
                },
            );
        }

        assert_eq!(queue_of_each_project.held_project_action("R-1"), None);
        assert!(queue_of_each_project.held_project_action("R-2").is_some());
        assert!(
            queue_of_each_project
                .held_project_action(&format!(
                    "R-{}",
                    FINISHED_PROJECT_ACTIONS_HELD_PER_PROJECT + 2
                ))
                .is_some()
        );
        assert_eq!(
            queue_of_each_project
                .actions_under_way()
                .iter()
                .map(|action| action.action_id.as_str())
                .collect::<Vec<_>>(),
            [format!(
                "R-{}",
                FINISHED_PROJECT_ACTIONS_HELD_PER_PROJECT + 2
            )]
        );
    }

    /// `queue_of_each_project` holding `action` waiting in its project's queue.
    fn hold_waiting(
        queue_of_each_project: &ProjectActionQueueOfEachProject,
        action: ProjectLifecycleAction,
    ) {
        queue_of_each_project
            .project_action_queue_of_each_project
            .lock()
            .entry(action.project_directory.clone())
            .or_default()
            .actions_waiting
            .push_back(QueuedProjectActionAndItsBody {
                action_id: action.action_id.clone(),
                body: Box::new(|_runner: &Runner| {}),
            });
        queue_of_each_project
            .project_actions_held
            .lock()
            .by_action_id
            .insert(action.action_id.clone(), action);
    }

    #[test]
    fn a_waiting_action_canceled_is_dropped_from_its_queue_and_finished_canceled() {
        let queue_of_each_project = ProjectActionQueueOfEachProject::default();
        hold_waiting(&queue_of_each_project, an_action_of("/srv/desk", "R-1"));
        hold_waiting(&queue_of_each_project, an_action_of("/srv/desk", "R-2"));

        let canceled = queue_of_each_project
            .cancel_the_project_action("R-1", |_running| panic!("R-1 never ran"))
            .expect("a waiting action is canceled");

        let ProjectActionCancelOutcome::DroppedFromItsQueue(dropped) = canceled else {
            panic!("a waiting action is dropped: {canceled:?}");
        };
        assert_eq!(dropped.state, ProjectLifecycleActionState::Canceled);
        assert_eq!(
            queue_of_each_project
                .project_action_queue_of_each_project
                .lock()[std::path::Path::new("/srv/desk")]
            .actions_waiting
            .iter()
            .map(|waiting| waiting.action_id.as_str())
            .collect::<Vec<_>>(),
            ["R-2"]
        );
        let refusal = queue_of_each_project
            .cancel_the_project_action("R-1", |_running| Ok(()))
            .expect_err("a finished action has nothing to cancel")
            .to_string();
        assert!(refusal.contains("already canceled"), "{refusal}");
        let refusal = queue_of_each_project
            .cancel_the_project_action("R-9", |_running| Ok(()))
            .expect_err("an action never held is refused")
            .to_string();
        assert!(refusal.contains("is not held"), "{refusal}");
    }

    #[test]
    fn a_running_action_canceled_finishes_canceled_with_the_projects_it_reached_once_it_sees_it() {
        let queue_of_each_project = ProjectActionQueueOfEachProject::default();
        let mut running = an_action_of("/srv/desk", "R-1");
        running.state = ProjectLifecycleActionState::InProgress;
        running.streams = ["camera", "preview"]
            .into_iter()
            .map(|project_id| CompOfAProjectAction {
                project_id: project_id.to_string(),
                display_name: project_id.to_string(),
                project_location: None,
                state: None,
            })
            .collect();
        queue_of_each_project
            .project_actions_held
            .lock()
            .by_action_id
            .insert("R-1".to_string(), running);
        let progress = ProjectActionProgress::of_the_project_action(&queue_of_each_project, "R-1");
        assert!(!progress.is_cancelled());

        let canceled = queue_of_each_project
            .cancel_the_project_action("R-1", |_running| Ok(()))
            .expect("a running action is asked to cancel");

        assert!(matches!(
            canceled,
            ProjectActionCancelOutcome::AskedOfTheRunningAction(ProjectLifecycleAction {
                state: ProjectLifecycleActionState::InProgress,
                ..
            })
        ));
        assert!(!progress.saw_its_cancel());
        assert!(progress.is_cancelled());
        progress.finish(Ok(vec![(
            "camera".to_string(),
            OpenProjectListingState::Running,
        )]));
        let finished = queue_of_each_project.held_project_action("R-1").unwrap();
        assert_eq!(finished.state, ProjectLifecycleActionState::Canceled);
        assert_eq!(
            finished
                .streams
                .iter()
                .map(|stream| stream.state)
                .collect::<Vec<_>>(),
            [Some(OpenProjectListingState::Running), None]
        );
        assert!(
            queue_of_each_project
                .project_actions_held
                .lock()
                .running_action_ids_whose_cancel_is_asked
                .is_empty()
        );
    }

    #[test]
    fn an_action_its_worker_took_before_marking_it_begun_answers_its_cancel_in_progress() {
        let queue_of_each_project = ProjectActionQueueOfEachProject::default();
        queue_of_each_project
            .project_actions_held
            .lock()
            .by_action_id
            .insert("R-1".to_string(), an_action_of("/srv/desk", "R-1"));

        let canceled = queue_of_each_project
            .cancel_the_project_action("R-1", |_running| Ok(()))
            .expect("a taken action is asked to cancel");

        let ProjectActionCancelOutcome::AskedOfTheRunningAction(asked) = canceled else {
            panic!("a taken action is running: {canceled:?}");
        };
        assert_eq!(asked.state, ProjectLifecycleActionState::InProgress);
        assert_eq!(
            queue_of_each_project
                .held_project_action("R-1")
                .unwrap()
                .state,
            ProjectLifecycleActionState::InProgress
        );
    }

    #[test]
    fn a_running_action_whose_cancel_is_refused_runs_on_unasked() {
        let queue_of_each_project = ProjectActionQueueOfEachProject::default();
        let mut running = an_action_of("/srv/desk", "R-1");
        running.state = ProjectLifecycleActionState::InProgress;
        queue_of_each_project
            .project_actions_held
            .lock()
            .by_action_id
            .insert("R-1".to_string(), running);

        let refusal = queue_of_each_project
            .cancel_the_project_action("R-1", |_running| {
                Err(Error::Configuration("it cannot be cut short".to_string()))
            })
            .expect_err("the refusal is the cancel's answer");

        assert!(refusal.to_string().contains("cannot be cut short"));
        assert!(
            !ProjectActionProgress::of_the_project_action(&queue_of_each_project, "R-1")
                .is_cancelled()
        );
    }

    #[test]
    fn action_ids_count_up_from_one_under_the_runtimes_id() {
        let queue_of_each_project = ProjectActionQueueOfEachProject::default();
        assert_eq!(queue_of_each_project.next_action_id("Rabc"), "Rabc-1");
        assert_eq!(queue_of_each_project.next_action_id("Rabc"), "Rabc-2");
        assert_eq!(the_number_of_the_action("Rabc-12"), 12);
    }
}
