// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::{HowALoadedProjectEnded, LoadedProjectInThisRuntime, what_a_panic_said};
use crate::core::context::RuntimeContext;
use crate::core::pubsub::RuntimeEvent;
use crate::core::runtime::ArmedTeardownWatchdogOfOneProject;
use crate::core::runtime::projects_loaded_in_this_runtime::project_actions_of_this_runtime::LoadedProjectHolding;
use crate::core::{Error, Result};

impl LoadedProjectInThisRuntime {
    /// Ask for this project's shutdown: its level moves to graceful and its own
    /// shutdown thread starts, once. A second request escalates nothing
    /// further.
    pub fn ask_for_this_projects_shutdown(&self, reason: &str) {
        let _entered_this_projects_log_route = self.log_route().enter_on_this_thread();
        if self.this_projects_shutdown_escalation().raise_to_graceful() {
            tracing::info!(
                reason,
                "the shutdown of the project `{}` was requested",
                self.project_id()
            );
            self.publish_on_this_projects_topic(RuntimeEvent::RuntimeShutdown);
        }
        self.start_this_projects_shutdown_thread_once();
    }

    pub fn force_this_projects_shutdown(&self, reason: &str) {
        let _entered_this_projects_log_route = self.log_route().enter_on_this_thread();
        if self.this_projects_shutdown_escalation().raise_to_forced() {
            tracing::warn!(
                reason,
                "the shutdown of the project `{}` was forced",
                self.project_id()
            );
        }
        self.start_this_projects_shutdown_thread_once();
    }

    /// Start the thread that arms this project's watchdog, stops the project,
    /// takes it out of the project table and marks it ended — once.
    fn start_this_projects_shutdown_thread_once(&self) {
        if self.shutdown_thread_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(this_project) = self.this_project.upgrade() else {
            return;
        };
        // Held until its handle is kept, so a watchdog that fires finds it.
        let mut shutdown_thread = self.shutdown_thread.lock();
        let started = std::thread::Builder::new()
            .name(format!("project-shutdown-{}", self.project_id()))
            .spawn(move || this_project.shut_this_project_down_under_its_watchdog());
        match started {
            Ok(started) => *shutdown_thread = Some(started),
            Err(spawn_failure) => {
                // Released so the next request, or the engine's next walk, retries.
                self.shutdown_thread_started.store(false, Ordering::SeqCst);
                tracing::error!(
                    "the shutdown thread of the project `{}` could not start; the next request \
                     retries it: {spawn_failure}",
                    self.project_id()
                );
            }
        }
    }

    fn shut_this_project_down_under_its_watchdog(self: Arc<Self>) {
        let _entered_this_projects_log_route = self.log_route().enter_on_this_thread();
        let watchdog = ArmedTeardownWatchdogOfOneProject::arm(
            self.project_id(),
            self.teardown_watchdog_budget,
            self.teardown_progress_note().clone(),
            {
                // Weak, so a disarmed watchdog thread that has not yet seen
                // its disarm holds nothing of the project or the engine.
                let this_project = Arc::downgrade(&self);
                move |what_its_teardown_was_waiting_on| {
                    if let Some(this_project) = this_project.upgrade() {
                        this_project.abandon_this_project_its_teardown_watchdog_fired_on(
                            what_its_teardown_was_waiting_on,
                        );
                    }
                }
            },
        );
        // Caught, so a panicking teardown still leaves the table and is marked
        // ended: its waiters would otherwise wait with nothing to bound them.
        let stop_outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.stop()))
            .unwrap_or_else(|teardown_panic| {
                if let Some(this_projects_runtime_context) = self.runtime_context.lock().take() {
                    self.free_the_shared_pool_entries_of_a_project_whose_teardown_panicked(
                        &this_projects_runtime_context,
                    );
                }
                self.release_every_surface_this_project_registered();
                Err(Error::Runtime(format!(
                    "its teardown panicked: {}",
                    what_a_panic_said(teardown_panic.as_ref())
                )))
            });
        drop(watchdog);
        if self.end_claimed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.engine_resources_shared_by_every_project
            .remove_from_the_project_table(&self);
        let how_it_ended = match stop_outcome {
            Ok(()) => HowALoadedProjectEnded::Stopped,
            Err(stop_failure) => {
                tracing::error!(
                    "the project `{}` failed to stop: {stop_failure}",
                    self.project_id()
                );
                HowALoadedProjectEnded::StoppedReportingAFailure(stop_failure.to_string())
            }
        };
        self.let_go_of_this_project_then_mark_it_ended(how_it_ended);
    }

    /// What this project's watchdog does on expiry: kill the project's helper
    /// process groups, count its hung teardown thread as abandoned, and unload
    /// it. Every other project is left running.
    fn abandon_this_project_its_teardown_watchdog_fired_on(
        self: Arc<Self>,
        what_its_teardown_was_waiting_on: String,
    ) {
        if self.end_claimed.swap(true, Ordering::SeqCst) {
            return;
        }
        let _entered_this_projects_log_route = self.log_route().enter_on_this_thread();
        let killed_helper_process_groups =
            crate::core::runtime::kill_every_registered_helper_process_group_of_one_project(
                self.project_tag(),
            );
        self.engine_resources_shared_by_every_project
            .remove_from_the_project_table(&self);
        tracing::error!(
            "the teardown of the project `{}` did not finish within {}s; it was still waiting on \
             {what_its_teardown_was_waiting_on}. Its {killed_helper_process_groups} helper \
             process group(s) were killed, its teardown thread was abandoned, and it was \
             unloaded; every other project keeps running.",
            self.project_id(),
            self.teardown_watchdog_budget.as_secs_f64(),
        );
        crate::core::runtime::count_threads_abandoned_in_this_process(
            1,
            &format!("the teardown of the project `{}`", self.project_id()),
            self.project_id(),
        );
        self.let_go_of_this_project_then_mark_it_ended(
            HowALoadedProjectEnded::AbandonedByItsTeardownWatchdog {
                what_its_teardown_was_waiting_on,
            },
        );
    }

    /// Write this comp's records to its project's log and its function-node
    /// states to its project's store, let go of the comp, then mark it ended — so a
    /// waiter that wakes finds them whole. A project a restart loads again keeps every
    /// state to resume from; one that lives with its host process forgets them, since
    /// nothing loads it again.
    fn let_go_of_this_project_then_mark_it_ended(
        self: Arc<Self>,
        how_it_ended: HowALoadedProjectEnded,
    ) {
        self.log_route().write_every_record_it_emitted_and_sync();
        let function_node_states_carried_for_every_project = &self
            .engine_resources_shared_by_every_project
            .function_node_states_carried_for_every_project;
        match self.holding() {
            LoadedProjectHolding::LivesWithTheHostProcess => {
                function_node_states_carried_for_every_project
                    .forget_every_state_of_the_project(self.project_id())
            }
            LoadedProjectHolding::RecordedByTheRuntime => {
                function_node_states_carried_for_every_project
                    .keep_the_states_of_a_project_that_ended(self.project_id())
            }
        }
        self.engine_resources_shared_by_every_project
            .note_the_threads_an_ended_project_abandoned(
                self.compiler.node_threads_it_abandoned(),
                match how_it_ended {
                    HowALoadedProjectEnded::AbandonedByItsTeardownWatchdog { .. } => {
                        self.shutdown_thread.lock().take()
                    }
                    _ => None,
                },
            );
        let the_end_of_this_project = Arc::clone(&self.the_end_of_this_project);
        drop(self);
        the_end_of_this_project.mark(how_it_ended);
    }

    /// How this project ended, `None` while it has not.
    pub fn how_this_project_ended(&self) -> Option<HowALoadedProjectEnded> {
        self.the_end_of_this_project.how_it_ended.lock().clone()
    }

    /// Whether this project has ended: shut down and out of the project table.
    pub fn has_ended(&self) -> bool {
        self.the_end_of_this_project.is_recorded()
    }

    /// Block for at most `budget` until this project has ended, saying whether
    /// it has.
    pub(crate) fn wait_for_this_projects_end_within(&self, budget: Duration) -> bool {
        let the_end = &self.the_end_of_this_project;
        let mut how_it_ended = the_end.how_it_ended.lock();
        if how_it_ended.is_none() {
            the_end.has_ended.wait_for(&mut how_it_ended, budget);
        }
        how_it_ended.is_some()
    }

    /// Free the shared pool entries a project whose teardown panicked last
    /// acquired, as its stop would have.
    fn free_the_shared_pool_entries_of_a_project_whose_teardown_panicked(
        &self,
        this_projects_runtime_context: &RuntimeContext,
    ) {
        // The panic may have come from this freeing; a second one must not
        // escape the shutdown thread before the project is marked ended.
        let freeing_outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            this_projects_runtime_context
                .gpu
                .free_every_unheld_shared_pool_entry_the_project_last_acquired(self.project_tag())
        }));
        if let Err(freeing_panic) = freeing_outcome {
            tracing::error!(
                "freeing the shared pool entries of the project `{}` panicked; they are freed \
                 once idle past the window instead: {}",
                self.project_id(),
                what_a_panic_said(freeing_panic.as_ref())
            );
        }
    }

    /// Release every surface this project registered with the engine's
    /// surface-sharing service, which keeps a registration from this process
    /// past its connection's close.
    pub(super) fn release_every_surface_this_project_registered(&self) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.engine_resources_shared_by_every_project
            .release_every_surface_registered_by(&self.surface_owner_key());
    }

    /// How this project ended as its waiters report it: `Ok` for a clean stop,
    /// else the failure, and `Ok` while it has not ended.
    pub(crate) fn how_this_project_ended_as_a_waiter_reports_it(&self) -> Result<()> {
        match self.how_this_project_ended() {
            None | Some(HowALoadedProjectEnded::Stopped) => Ok(()),
            Some(HowALoadedProjectEnded::StoppedReportingAFailure(stop_failure)) => {
                Err(Error::Runtime(format!(
                    "the project `{}` failed to stop: {stop_failure}",
                    self.project_id()
                )))
            }
            Some(HowALoadedProjectEnded::AbandonedByItsTeardownWatchdog {
                what_its_teardown_was_waiting_on,
            }) => Err(Error::Runtime(format!(
                "the teardown of the project `{}` outlived its watchdog while waiting on \
                 {what_its_teardown_was_waiting_on}; the project was abandoned and unloaded",
                self.project_id()
            ))),
        }
    }

    pub fn node_threads_abandoned_and_still_running(
        &self,
    ) -> Vec<crate::core::runtime::NodeDisplayNameAndId> {
        self.compiler.node_threads_abandoned_and_still_running()
    }

    /// Kill any describe or cast this project's interpreter is running out of project and refuse
    /// every later one — its host's user interrupted the load that started it.
    pub fn interrupt_every_node_interpreter_run_out_of_project(&self) {
        self.node_interpreter_launch_record
            .interrupt_every_run_out_of_project();
    }
}
