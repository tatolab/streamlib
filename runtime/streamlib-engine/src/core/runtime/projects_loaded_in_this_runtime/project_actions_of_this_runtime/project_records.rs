// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

impl Runner {
    /// Record this runtime's projects in `projects_directory`, created
    /// owner-only when absent. Refused a second time; a runtime never given
    /// one records no project, and so runs none.
    pub fn record_projects_in_the_state_directory(&self, projects_directory: &Path) -> Result<()> {
        if let Some(project_records) = self.project_records() {
            return Err(Error::Configuration(format!(
                "this runtime already records its projects in {}; it records them in one \
                 directory for its life",
                project_records.projects_directory().display()
            )));
        }
        let project_records =
            Arc::new(ProjectRecordsInTheStateDirectory::open(projects_directory)?);
        self.project_actions
            .project_records
            .set(project_records)
            .map_err(|_| {
                Error::Configuration(format!(
                    "this runtime was handed a projects directory twice at once; it records its \
                     projects in {} only",
                    projects_directory.display()
                ))
            })?;
        Ok(())
    }

    /// Every loaded comp of the project in `project_directory`.
    pub(super) fn loaded_projects_of_the_project(
        &self,
        project_directory: &Path,
    ) -> Vec<Arc<LoadedProjectInThisRuntime>> {
        self.every_loaded_project()
            .into_iter()
            .filter(|loaded| the_same_directory(loaded.project_directory(), project_directory))
            .collect()
    }

    /// The ids of every record of the project in `project_directory`, those an
    /// earlier runtime wrote that name it included.
    pub(super) fn ids_of_every_record_of_the_project(
        &self,
        project_directory: &Path,
    ) -> Vec<String> {
        let Some(project_records) = self.project_records() else {
            return Vec::new();
        };
        project_records
            .read_every()
            .into_iter()
            .filter_map(|read| match read {
                Ok(ProjectRecordAsRead::Current(record))
                    if the_same_directory(
                        &record.location.project_directory,
                        project_directory,
                    ) =>
                {
                    Some(record.project_id)
                }
                Ok(ProjectRecordAsRead::RecordedByAnEarlierRuntime(earlier))
                    if earlier
                        .project_directory
                        .as_deref()
                        .is_some_and(|recorded| {
                            the_same_directory(recorded, project_directory)
                        }) =>
                {
                    Some(earlier.project_id)
                }
                _ => None,
            })
            .collect()
    }

    /// Take the pending mark of the action `action_id` off the record of
    /// `project_id`, when it has one.
    pub(super) fn finish_the_pending_project_action_on_the_record(
        &self,
        project_id: &str,
        action_id: &str,
    ) {
        let Some(project_records) = self.project_records() else {
            return;
        };
        if let Err(not_finished) = project_records.change_the_record(project_id, |record| {
            record.finish_the_pending_project_action(action_id);
        }) {
            tracing::error!(
                "the project action {action_id} stays pending on the record of the project \
                 `{project_id}`: {not_finished}"
            );
        }
    }

    /// Why the record of `project`, a project the runtime records, holds it failed; `None` when
    /// it records it not failed, or records none.
    pub(super) fn why_the_record_of_a_loaded_project_holds_it_failed(
        &self,
        project: &LoadedProjectInThisRuntime,
    ) -> Option<ProjectFailure> {
        if project.holding() != LoadedProjectHolding::RecordedByTheRuntime {
            return None;
        }
        match self.project_record_of_the_id(project.project_id()) {
            Ok(Some(ProjectRecordAsRead::Current(record))) => record.failure(),
            _ => None,
        }
    }

    /// Why `project`, a loaded project, cannot run: its project's `.venv` not made, which its
    /// record holds and which leaves every node of its graph undescribed, before what its graph as
    /// held says, then any other failure its record holds; `None` when it can run.
    fn why_a_loaded_project_cannot_run(
        &self,
        project: &LoadedProjectInThisRuntime,
    ) -> Option<ProjectFailure> {
        let recorded_failure = self.why_the_record_of_a_loaded_project_holds_it_failed(project);
        if let Some(venv_not_made) = recorded_failure
            .as_ref()
            .filter(|failure| failure.kind == ProjectFailureKind::ProjectVenvNotMade)
        {
            return Some(venv_not_made.clone());
        }
        project
            .why_its_graph_as_held_keeps_this_comp_from_running()
            .or(recorded_failure)
    }

    /// Every project the runtime holds, by id: each loaded project, then each
    /// record not loaded — one an earlier runtime wrote listed failed. A record
    /// that cannot be read is logged and left out.
    pub fn list_open_projects(&self) -> Vec<OpenProjectListing> {
        let mut listings: Vec<OpenProjectListing> = self
            .every_loaded_project()
            .iter()
            .map(|project| {
                let why_it_cannot_run = self.why_a_loaded_project_cannot_run(project);
                let state = if why_it_cannot_run.is_some() {
                    OpenProjectListingState::Failed
                } else {
                    OpenProjectListingState::Running
                };
                let condition = the_condition_of_a_project(
                    ProjectLoadOnTheWire::Loaded,
                    why_it_cannot_run.as_ref().map(ProjectFailure::diagnostic),
                    project.diagnostics_of_its_nodes(),
                );
                OpenProjectListing {
                    project_id: project.project_id().to_string(),
                    display_name: project.display_name(),
                    project_location: Some(project.project_location().clone()),
                    state,
                    node_count: Some(project.node_count()),
                    failed_because: why_it_cannot_run.map(|failure| failure.words),
                    condition,
                    capture_devices_whose_access_was_never_asked_for: project
                        .capture_devices_whose_access_was_never_asked_for(),
                    project_action_under_way: None,
                    project_time_held: project.project_time_is_held(),
                }
            })
            .collect();
        if let Some(project_records) = self.project_records() {
            for read in project_records.read_every() {
                let listing = match read {
                    Ok(ProjectRecordAsRead::Current(record)) => {
                        let record = failed_for_the_lost_gpu_where_it_ended_for_it(record);
                        OpenProjectListing {
                            state: record.listing_state(),
                            project_time_held: record.project_time_held,
                            condition: the_condition_of_a_project_recorded_not_loaded(&record),
                            display_name: the_display_name_of_the_comp_at(
                                &record.location,
                                &record.project_id,
                            ),
                            project_id: record.project_id,
                            project_location: Some(record.location),
                            node_count: None,
                            failed_because: record.failed_because,
                            capture_devices_whose_access_was_never_asked_for: Vec::new(),
                            project_action_under_way: None,
                        }
                    }
                    Ok(ProjectRecordAsRead::RecordedByAnEarlierRuntime(earlier)) => {
                        OpenProjectListing {
                            state: OpenProjectListingState::Failed,
                            condition: the_condition_of_a_project(
                                ProjectLoadOnTheWire::NotLoaded,
                                Some(DiagnosticOnTheWire::of(
                                    DiagnosticKindOnTheWire::RecordedByAnEarlierRuntime,
                                    DiagnosticPlaceOnTheWire::Project,
                                    earlier.failed_because(),
                                )),
                                Vec::new(),
                            ),
                            failed_because: Some(earlier.failed_because()),
                            display_name: earlier.project_id.clone(),
                            project_id: earlier.project_id,
                            project_location: None,
                            node_count: None,
                            capture_devices_whose_access_was_never_asked_for: Vec::new(),
                            project_action_under_way: None,
                            project_time_held: false,
                        }
                    }
                    Err(unreadable) => {
                        tracing::warn!("{unreadable}; it is left out of the project listing");
                        continue;
                    }
                };
                if listings
                    .iter()
                    .any(|listed| listed.project_id == listing.project_id)
                {
                    continue;
                }
                listings.push(listing);
            }
        }
        self.show_the_projects_actions_under_way_prepare(&mut listings);
        listings.sort_by(|first, second| first.project_id.cmp(&second.project_id));
        listings
    }

    // =========================================================================
    // Helpers
    // =========================================================================

    pub(super) fn project_records(&self) -> Option<&ProjectRecordsInTheStateDirectory> {
        self.project_actions.project_records.get().map(Arc::as_ref)
    }

    pub(super) fn project_record_of_the_id(
        &self,
        project_id: &str,
    ) -> Result<Option<ProjectRecordAsRead>> {
        match self.project_records() {
            Some(project_records) => Ok(project_records.read(project_id)?),
            None => Ok(None),
        }
    }

    /// The record of `project_id` this runtime writes, refused naming why a
    /// record an earlier runtime wrote is failed.
    pub(super) fn current_project_record_of_the_id(
        &self,
        project_id: &str,
    ) -> Result<Option<ProjectRecord>> {
        match self.project_record_of_the_id(project_id)? {
            Some(ProjectRecordAsRead::Current(record)) => Ok(Some(record)),
            Some(ProjectRecordAsRead::RecordedByAnEarlierRuntime(earlier)) => {
                Err(Error::Runtime(format!(
                    "the project `{project_id}` is failed: {}",
                    earlier.failed_because()
                )))
            }
            None => Ok(None),
        }
    }

    /// Change the record of the project `project_id` with `edit` when there is
    /// one, refused when the runtime records no project.
    pub(super) fn change_the_record_of_the_project(
        &self,
        project_id: &str,
        edit: impl FnOnce(&mut ProjectRecord),
    ) -> Result<()> {
        match self.project_records() {
            Some(project_records) => project_records
                .change_the_record(project_id, edit)
                .map(drop),
            None => Err(Error::Configuration(format!(
                "the project `{project_id}` was not recorded: this runtime records no project"
            ))),
        }
    }

    pub(super) fn a_project_this_runtime_does_not_hold(&self, project_id: &str) -> Error {
        Error::NotFound(format!(
            "no project with the id `{project_id}` is loaded or recorded in this runtime. Loaded: \
             {}. Recorded: {}",
            self.loaded_project_ids_listed_for_a_refusal(),
            self.recorded_project_ids_listed_for_a_refusal()
        ))
    }

    pub(super) fn recorded_project_ids_listed_for_a_refusal(&self) -> String {
        let recorded_ids: Vec<String> = self
            .project_records()
            .map(|project_records| {
                project_records
                    .read_every()
                    .into_iter()
                    .filter_map(|read| read.ok())
                    .map(|read| match read {
                        ProjectRecordAsRead::Current(record) => match record.listing_state() {
                            OpenProjectListingState::Running => record.project_id,
                            state => format!("{} ({state})", record.project_id),
                        },
                        ProjectRecordAsRead::RecordedByAnEarlierRuntime(earlier) => format!(
                            "{} ({}, recorded by an earlier runtime)",
                            earlier.project_id,
                            OpenProjectListingState::Failed
                        ),
                    })
                    .collect()
            })
            .unwrap_or_default();
        names_listed_for_a_refusal(recorded_ids, "none")
    }

    /// The record of the comp at `project_location`, its project and comp asset, when one
    /// is recorded, wherever the project sat when it was.
    pub(super) fn the_record_of_the_project_at(
        &self,
        project_records: &ProjectRecordsInTheStateDirectory,
        project_location: &ProjectLocation,
    ) -> Option<ProjectRecord> {
        project_records
            .read_every()
            .into_iter()
            .find_map(|read| match read {
                Ok(ProjectRecordAsRead::Current(record))
                    if record.location.is_the_same_project_as(project_location) =>
                {
                    Some(record)
                }
                _ => None,
            })
    }

    /// Every record of the project in `project_directory` that reads.
    pub(super) fn current_records_of_the_project(
        &self,
        project_directory: &Path,
    ) -> Vec<ProjectRecord> {
        self.ids_of_every_record_of_the_project(project_directory)
            .iter()
            .filter_map(|project_id| {
                self.current_project_record_of_the_id(project_id)
                    .ok()
                    .flatten()
            })
            .collect()
    }
}

/// `record`, of a project not loaded, failed for the lost GPU where it is lost, which shut down
/// every project it ran: one neither closed nor failed otherwise. The record in the state directory
/// stays as it is, so the runtime's next start loads the project again.
fn failed_for_the_lost_gpu_where_it_ended_for_it(record: ProjectRecord) -> ProjectRecord {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if !record.closed
        && !record.is_failed()
        && let Err(lost) = crate::vulkan::rhi::device::device_loss::refuse_where_the_gpu_is_lost()
    {
        let mut ended_for_it = record;
        ended_for_it.fail_as(ProjectFailureKind::GpuLost, lost.to_string());
        return ended_for_it;
    }
    record
}

/// The condition of the project `record` records, not loaded: its failure as its record says.
fn the_condition_of_a_project_recorded_not_loaded(
    record: &ProjectRecord,
) -> ProjectConditionOnTheWire {
    the_condition_of_a_project(
        ProjectLoadOnTheWire::NotLoaded,
        record.failure().as_ref().map(ProjectFailure::diagnostic),
        Vec::new(),
    )
}
