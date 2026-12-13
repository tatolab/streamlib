// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

impl Runner {
    /// The next project action id of this runtime.
    pub(super) fn next_project_action_id(&self) -> String {
        self.project_actions
            .project_action_queue_of_each_project
            .next_action_id(
                self.engine_resources_shared_by_every_project
                    .runtime_id
                    .as_str(),
            )
    }

    /// How the running project action `action_id` reports its progress, it
    /// marked in progress.
    pub(super) fn progress_of_the_project_action(
        &self,
        action_id: &str,
    ) -> ProjectActionProgress<'_> {
        let progress = ProjectActionProgress::of_the_project_action(
            &self.project_actions.project_action_queue_of_each_project,
            action_id,
        );
        progress.has_begun();
        progress
    }

    /// The project action `action_id`, refused when the engine never held it or
    /// let it go among its project's older finished actions; its records stay
    /// in the project's log.
    pub fn describe_project_action(&self, action_id: &str) -> Result<ProjectLifecycleAction> {
        self.project_actions
            .project_action_queue_of_each_project
            .held_project_action(action_id)
            .ok_or_else(|| a_project_action_not_held(action_id))
    }

    /// Every queued or running project action, the earliest queued first.
    pub fn project_actions_under_way(&self) -> Vec<ProjectLifecycleAction> {
        self.project_actions
            .project_action_queue_of_each_project
            .actions_under_way()
    }

    /// Receive the id of each project action as it is queued or changes — its state, its step,
    /// its projects or its venv sync — from now on.
    pub fn listen_for_each_project_action_change(
        &self,
    ) -> tokio::sync::broadcast::Receiver<String> {
        self.project_actions
            .project_action_queue_of_each_project
            .listen_for_each_project_action_change()
    }

    /// Cancel the project action `action_id`. One still queued is dropped,
    /// its pending marks taken off its projects' records, and finished
    /// canceled. A running load stops at the step it is on and
    /// finishes canceled once it sees the cancel: a project it was loading is
    /// recorded failed, and the projects it had not reached stay as recorded.
    /// Refused for a running close, removal or delete, whose unload cannot be cut
    /// short, and for an action already finished or not held.
    pub fn cancel_project_action(&self, action_id: &str) -> Result<ProjectLifecycleAction> {
        let canceled = self
            .project_actions
            .project_action_queue_of_each_project
            .cancel_the_project_action(action_id, refuse_the_cancel_of_a_running_unload)?;
        let action = match canceled {
            ProjectActionCancelOutcome::DroppedFromItsQueue(action) => {
                for project in &action.comps {
                    self.finish_the_pending_project_action_on_the_record(
                        &project.project_id,
                        action_id,
                    );
                }
                action
            }
            ProjectActionCancelOutcome::AskedOfTheRunningAction(action) => action,
        };
        ProjectLogRouteEntry::for_the_project_in(
            &action.project_directory,
            self.engine_resources_shared_by_every_project
                .runtime_id
                .as_str(),
            Some(action_id),
        )
        .run_entered(|| {
            tracing::info!(
                "the project action {action_id} ({}) was asked to cancel while {}",
                action.kind.as_str(),
                action.state.as_str()
            )
        });
        Ok(action)
    }

    /// Show each project an action under way works on `preparing` — or
    /// `closing`, for an action that unloads it — with the action and its
    /// step, no `failed_because` and its condition as the action changes it, the earliest
    /// action on a project winning:
    /// the comps the action names, else the project's listed ones.
    pub(super) fn show_the_projects_actions_under_way_prepare(
        &self,
        listings: &mut Vec<OpenProjectListing>,
    ) {
        let mut projects_an_earlier_action_works_on: Vec<String> = Vec::new();
        for action in self
            .project_actions
            .project_action_queue_of_each_project
            .actions_under_way()
        {
            if !action.kind.works_on_its_projects_comps() {
                continue;
            }
            let working_on_it = ProjectActionWorkingOnAComp {
                action_id: action.action_id.clone(),
                step: action.step,
            };
            let state_it_shows = if action.kind.unloads_its_comps() {
                OpenProjectListingState::Closing
            } else {
                OpenProjectListingState::Preparing
            };
            let projects_it_works_on: Vec<(String, String, Option<ProjectLocation>)> =
                if action.comps.is_empty() {
                    let listed_of_the_project: Vec<(String, String, Option<ProjectLocation>)> =
                        listings
                            .iter()
                            .filter_map(|listing| {
                                let location = listing.project_location.as_ref()?;
                                the_same_directory(
                                    &location.project_directory,
                                    &action.project_directory,
                                )
                                .then(|| {
                                    (
                                        listing.project_id.clone(),
                                        listing.display_name.clone(),
                                        Some(location.clone()),
                                    )
                                })
                            })
                            .collect();
                    if listed_of_the_project.iter().any(|(project_id, _, _)| {
                        projects_an_earlier_action_works_on.contains(project_id)
                    }) {
                        continue;
                    }
                    listed_of_the_project
                } else {
                    action
                        .comps
                        .iter()
                        .filter(|project| project.state.is_none())
                        .map(|project| {
                            (
                                project.project_id.clone(),
                                project.display_name.clone(),
                                project.project_location.clone(),
                            )
                        })
                        .collect()
                };
            for (project_id, display_name, project_location) in projects_it_works_on {
                if projects_an_earlier_action_works_on.contains(&project_id) {
                    continue;
                }
                projects_an_earlier_action_works_on.push(project_id.clone());
                match listings
                    .iter_mut()
                    .find(|listing| listing.project_id == project_id)
                {
                    Some(listing) => {
                        listing.state = state_it_shows;
                        listing.failed_because = None;
                        listing.condition = the_condition_while_an_action_works_on_it(
                            action.kind,
                            listing.condition.clone(),
                        );
                        listing.project_action_under_way = Some(working_on_it.clone());
                    }
                    None => listings.push(OpenProjectListing {
                        project_id,
                        display_name,
                        project_location,
                        state: state_it_shows,
                        node_count: None,
                        failed_because: None,
                        condition: the_condition_while_an_action_works_on_it(
                            action.kind,
                            ProjectConditionOnTheWire::healthy(ProjectLoadOnTheWire::NotLoaded),
                        ),
                        capture_devices_whose_access_was_never_asked_for: Vec::new(),
                        project_action_under_way: Some(working_on_it.clone()),
                        project_time_held: false,
                    }),
                }
            }
        }
    }
}
