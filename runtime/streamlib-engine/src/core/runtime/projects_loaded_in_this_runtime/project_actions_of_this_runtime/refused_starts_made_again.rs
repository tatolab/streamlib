// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A comp whose start was refused stays loaded, its graph there to read and edit, and the
//! runtime starts it again by itself: after waits that double, and at once on each edit of it,
//! always from the graph it holds then, until a start lands or nothing is left to start. One the
//! lost GPU refused waits for the next runtime.

use std::sync::Weak;

use tokio::sync::Notify;
use tokio::time::Instant;

use super::*;
use crate::core::child_process_restart_backoff::DoublingWait;
use crate::core::pubsub::{
    Event, EventListener, LoadedProjectIdentity, PUBSUB, RuntimeEvent, topics,
};

/// What one start again of a project whose start was refused came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AStartAgain {
    /// It started.
    Landed,
    /// It was refused again, and the project still waits to start.
    RefusedAgain,
    /// It was not tried, and the project still waits to start: a close or removal queued on it may
    /// yet be canceled, or its record could not be read.
    NotYet,
    /// Nothing is left to start: the project ended or was taken out of the runtime, a close reached
    /// it, or it was refused for a reason a start again by this runtime does not cure.
    NothingLeftToStart,
}

impl Runner {
    /// Hold `project`, whose start was refused as `refused_as`, loaded with its graph kept to read
    /// and edit, and, when this runtime makes such a start again, start it again by itself: after
    /// waits that double, and at once on each edit of it, from the graph it holds then. Unloaded
    /// instead while the machine shuts down, or when its graph is not put back.
    pub(super) fn hold_a_project_whose_start_was_refused_and_start_it_again(
        &self,
        project: &Arc<LoadedProjectInThisRuntime>,
        refused_as: ProjectFailureKind,
    ) {
        hold_a_comp_whose_start_was_refused_from_its_document(project);
        if project.has_ended() || !refused_as.is_a_refused_start_this_runtime_makes_again() {
            return;
        }
        let Some(runner) = self
            .project_actions
            .project_action_queue_of_each_project
            .the_runner_actions_run_on()
        else {
            project.log_route().run_entered(|| {
                tracing::warn!(
                    "the project `{}` is held, and not started again: no runner runs its actions",
                    project.project_id()
                )
            });
            return;
        };
        let edits = EditsOfOneProjectFromNowOn::of_or_never(project);
        project.start_again_by(self.tokio_handle().spawn(
            start_again_until_nothing_is_left_to_start(runner, Arc::downgrade(project), edits),
        ));
    }

    /// Start `project` again, its start refused, unless nothing is left to start: it is the
    /// project of its id this runtime holds, held from its document, and its record says the runtime starts
    /// it again by itself. A start that lands forgets the refused start on its record; one
    /// refused again holds the project as its first refusal did and records the new refusal.
    fn start_again_a_project_whose_start_was_refused(
        &self,
        project: &Arc<LoadedProjectInThisRuntime>,
    ) -> AStartAgain {
        let _one_project_action_at_a_time =
            self.project_actions.one_project_action_at_a_time.lock();
        let project_id = project.project_id().to_string();
        let still_this_project = self
            .loaded_project_of_the_id_when_loaded(&project_id)
            .is_some_and(|loaded| Arc::ptr_eq(&loaded, project));
        if !still_this_project
            || is_the_machines_shutdown_requested()
            || project.has_ended()
            || !project.is_held_from_its_document()
        {
            return AStartAgain::NothingLeftToStart;
        }
        match self.current_project_record_of_the_id(&project_id) {
            Ok(Some(record)) if record.starts_again_by_itself() => {}
            Ok(Some(record)) if record.waits_to_start_again() => return AStartAgain::NotYet,
            Ok(_) => return AStartAgain::NothingLeftToStart,
            Err(unreadable) => {
                tracing::warn!(
                    "the project `{project_id}` is started again once its record reads: {unreadable}"
                );
                return AStartAgain::NotYet;
            }
        }
        let started = project.log_route().run_entered(|| project.start());
        match started {
            Ok(()) => {
                project.log_route().run_entered(|| {
                    tracing::info!(
                        "the project `{project_id}`, its start refused, was started again by the \
                         runtime"
                    )
                });
                if let Err(not_recorded) = self.change_the_record_of_the_project(
                    &project_id,
                    ProjectRecord::forget_its_refused_start,
                ) {
                    tracing::error!(
                        "the project `{project_id}` started again, and its refused start was not \
                         forgotten on its record: {not_recorded}"
                    );
                }
                AStartAgain::Landed
            }
            Err(start_refusal) => {
                let made_again = start_refusal
                    .kind
                    .is_a_refused_start_this_runtime_makes_again();
                project.log_route().run_entered(|| {
                    tracing::warn!(
                        "the project `{project_id}` was refused its start again{}: {start_refusal}",
                        if made_again {
                            ", and is started again after its next wait or edit"
                        } else {
                            ""
                        }
                    )
                });
                hold_a_comp_whose_start_was_refused_from_its_document(project);
                let ended = project.has_ended();
                if let Err(not_recorded) =
                    self.change_the_record_of_the_project(&project_id, |record| {
                        record.record_its_refused_start(
                            start_refusal.kind,
                            start_refusal.to_string(),
                            ended,
                        );
                    })
                {
                    tracing::error!("{not_recorded}");
                }
                if made_again && !ended {
                    AStartAgain::RefusedAgain
                } else {
                    AStartAgain::NothingLeftToStart
                }
            }
        }
    }
}

/// Start the project `project` again, its start refused, on `runner`, until a start lands or
/// nothing is left to start: once each wait — one second at first, doubling to thirty — has
/// passed since the last timed start, and at once on each edit `edits` hears. Each start runs off
/// the async workers, and the runner is held only while one runs, so it is never let go on them.
async fn start_again_until_nothing_is_left_to_start(
    runner: Weak<Runner>,
    project: Weak<LoadedProjectInThisRuntime>,
    mut edits: EditsOfOneProjectFromNowOn,
) {
    let mut waits = DoublingWait::new();
    let mut next_timed_start = Instant::now() + waits.take();
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(next_timed_start) => {
                next_timed_start = Instant::now() + waits.take();
            }
            () = edits.the_next_one() => {}
        }
        let (runner, project) = (Weak::clone(&runner), Weak::clone(&project));
        let started_again = tokio::task::spawn_blocking(move || {
            let (Some(runner), Some(project)) = (runner.upgrade(), project.upgrade()) else {
                return WhatComesNext::NothingMore;
            };
            match runner.start_again_a_project_whose_start_was_refused(&project) {
                // Heard afresh past the refused start's own hold, which put the graph back and
                // announced it.
                AStartAgain::RefusedAgain => WhatComesNext::AnotherStartHearing(
                    EditsOfOneProjectFromNowOn::of_or_never(&project),
                ),
                AStartAgain::NotYet => WhatComesNext::AnotherStart,
                AStartAgain::Landed | AStartAgain::NothingLeftToStart => WhatComesNext::NothingMore,
            }
        })
        .await;
        match started_again {
            Ok(WhatComesNext::AnotherStartHearing(edits_from_now_on)) => edits = edits_from_now_on,
            Ok(WhatComesNext::AnotherStart) => {}
            Ok(WhatComesNext::NothingMore) => return,
            Err(start_again_ended) => {
                tracing::error!(
                    "a project whose start was refused is no longer started again: \
                     {start_again_ended}"
                );
                return;
            }
        }
    }
}

/// What follows one start again, for the task that makes them.
enum WhatComesNext {
    /// Another start after the next wait or edit, the edits heard from now on.
    AnotherStartHearing(EditsOfOneProjectFromNowOn),
    /// Another start after the next wait or edit, the edits heard as before.
    AnotherStart,
    /// No more starts.
    NothingMore,
}

/// The edits of one loaded comp — of its graph, or of a value one of its inputs reads —
/// announced after it began to hear them.
struct EditsOfOneProjectFromNowOn {
    an_edit_landed: Arc<Notify>,
    /// Held so the subscription lives as long as this; `None` for edits never heard.
    _subscription: Option<Arc<parking_lot::Mutex<dyn EventListener>>>,
}

impl EditsOfOneProjectFromNowOn {
    /// The edits of the project `project` announced from now on.
    fn of(project: &LoadedProjectIdentity) -> Result<Self> {
        let an_edit_landed = Arc::new(Notify::new());
        let subscription: Arc<parking_lot::Mutex<dyn EventListener>> =
            Arc::new(parking_lot::Mutex::new(EditsHeardOnAProjectsTopic {
                an_edit_landed: Arc::clone(&an_edit_landed),
            }));
        PUBSUB.subscribe(&topics::loaded_project(project), Arc::clone(&subscription))?;
        Ok(Self {
            an_edit_landed,
            _subscription: Some(subscription),
        })
    }

    /// The edits of `project` announced from now on, or none ever when they cannot be heard, the
    /// project then started again only after its waits.
    fn of_or_never(project: &LoadedProjectInThisRuntime) -> Self {
        Self::of(project.loaded_project_identity()).unwrap_or_else(|not_heard| {
            project.log_route().run_entered(|| {
                tracing::warn!(
                    "the project `{}` is started again only after its waits, its edits not \
                     heard: {not_heard}",
                    project.project_id()
                )
            });
            Self::never()
        })
    }

    /// No edit, ever.
    fn never() -> Self {
        Self {
            an_edit_landed: Arc::new(Notify::new()),
            _subscription: None,
        }
    }

    /// Once the next edit not yet waited on has landed.
    async fn the_next_one(&mut self) {
        self.an_edit_landed.notified().await;
    }
}

/// Wakes the one waiting on [`EditsOfOneProjectFromNowOn`] at each edit its project's topic
/// announces.
struct EditsHeardOnAProjectsTopic {
    an_edit_landed: Arc<Notify>,
}

impl EventListener for EditsHeardOnAProjectsTopic {
    fn on_event(&mut self, event: &Event) -> Result<()> {
        if let Event::OfALoadedProject {
            event: RuntimeEvent::GraphDidChange | RuntimeEvent::InputValueDidChange { .. },
            ..
        } = event
        {
            self.an_edit_landed.notify_one();
        }
        Ok(())
    }

    /// A lost event may have been an edit, so it is heard as one.
    fn on_events_lost(&mut self, _lost_event_count: u64) -> Result<()> {
        self.an_edit_landed.notify_one();
        Ok(())
    }
}
