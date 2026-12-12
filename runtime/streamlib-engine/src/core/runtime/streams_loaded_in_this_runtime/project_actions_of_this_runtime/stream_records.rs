// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

impl Runner {
    /// Record this runtime's streams in `streams_directory`, created
    /// owner-only when absent. Refused a second time; a runtime never given
    /// one records no stream, and so runs none.
    pub fn record_streams_in_the_state_directory(&self, streams_directory: &Path) -> Result<()> {
        if let Some(stream_records) = self.stream_records() {
            return Err(Error::Configuration(format!(
                "this runtime already records its streams in {}; it records them in one \
                 directory for its life",
                stream_records.streams_directory().display()
            )));
        }
        let stream_records = Arc::new(StreamRecordsInTheStateDirectory::open(streams_directory)?);
        self.project_actions
            .stream_records
            .set(stream_records)
            .map_err(|_| {
                Error::Configuration(format!(
                    "this runtime was handed a streams directory twice at once; it records its \
                     streams in {} only",
                    streams_directory.display()
                ))
            })?;
        Ok(())
    }

    /// Every loaded stream of the project in `project_directory`.
    pub(super) fn loaded_streams_of_the_project(
        &self,
        project_directory: &Path,
    ) -> Vec<Arc<LoadedStreamInThisRuntime>> {
        self.every_loaded_stream()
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
        let Some(stream_records) = self.stream_records() else {
            return Vec::new();
        };
        stream_records
            .read_every()
            .into_iter()
            .filter_map(|read| match read {
                Ok(StreamRecordAsRead::Current(record))
                    if the_same_directory(
                        &record.location.project_directory,
                        project_directory,
                    ) =>
                {
                    Some(record.project_id)
                }
                Ok(StreamRecordAsRead::RecordedByAnEarlierRuntime(earlier))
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
        let Some(stream_records) = self.stream_records() else {
            return;
        };
        if let Err(not_finished) = stream_records.change_the_record(project_id, |record| {
            record.finish_the_pending_project_action(action_id);
        }) {
            tracing::error!(
                "the project action {action_id} stays pending on the record of the stream \
                 `{project_id}`: {not_finished}"
            );
        }
    }

    /// Why the record of `stream`, a stream the runtime records, holds it failed; `None` when
    /// it records it not failed, or records none.
    pub(super) fn why_the_record_of_a_loaded_stream_holds_it_failed(
        &self,
        stream: &LoadedStreamInThisRuntime,
    ) -> Option<ProjectFailure> {
        if stream.holding() != LoadedStreamHolding::RecordedByTheRuntime {
            return None;
        }
        match self.stream_record_of_the_id(stream.project_id()) {
            Ok(Some(StreamRecordAsRead::Current(record))) => record.failure(),
            _ => None,
        }
    }

    /// Why `stream`, a loaded stream, cannot run: its project's `.venv` not made, which its
    /// record holds and which leaves every node of its graph undescribed, before what its graph as
    /// held says, then any other failure its record holds; `None` when it can run.
    fn why_a_loaded_stream_cannot_run(
        &self,
        stream: &LoadedStreamInThisRuntime,
    ) -> Option<ProjectFailure> {
        let recorded_failure = self.why_the_record_of_a_loaded_stream_holds_it_failed(stream);
        if let Some(venv_not_made) = recorded_failure
            .as_ref()
            .filter(|failure| failure.kind == ProjectFailureKind::ProjectVenvNotMade)
        {
            return Some(venv_not_made.clone());
        }
        stream
            .why_its_graph_as_held_keeps_this_stream_from_running()
            .or(recorded_failure)
    }

    /// Every stream the runtime holds, by id: each loaded stream, then each
    /// record not loaded — one an earlier runtime wrote listed failed. A record
    /// that cannot be read is logged and left out.
    pub fn list_open_projects(&self) -> Vec<OpenProjectListing> {
        let mut listings: Vec<OpenProjectListing> = self
            .every_loaded_stream()
            .iter()
            .map(|stream| {
                let why_it_cannot_run = self.why_a_loaded_stream_cannot_run(stream);
                let state = if why_it_cannot_run.is_some() {
                    OpenProjectListingState::Failed
                } else {
                    OpenProjectListingState::Running
                };
                let condition = the_condition_of_a_stream(
                    ProjectLoadOnTheWire::Loaded,
                    why_it_cannot_run.as_ref().map(ProjectFailure::diagnostic),
                    stream.diagnostics_of_its_nodes(),
                );
                OpenProjectListing {
                    project_id: stream.project_id().to_string(),
                    display_name: stream.display_name(),
                    stream_location: Some(stream.stream_location().clone()),
                    state,
                    node_count: Some(stream.node_count()),
                    failed_because: why_it_cannot_run.map(|failure| failure.words),
                    condition,
                    capture_devices_whose_access_was_never_asked_for: stream
                        .capture_devices_whose_access_was_never_asked_for(),
                    project_action_under_way: None,
                    stream_time_held: stream.stream_time_is_held(),
                }
            })
            .collect();
        if let Some(stream_records) = self.stream_records() {
            for read in stream_records.read_every() {
                let listing = match read {
                    Ok(StreamRecordAsRead::Current(record)) => OpenProjectListing {
                        state: record.listing_state(),
                        stream_time_held: record.stream_time_held,
                        condition: the_condition_of_a_stream_recorded_not_loaded(&record),
                        display_name: the_display_name_of_the_stream_at(
                            &record.location,
                            &record.project_id,
                        ),
                        project_id: record.project_id,
                        stream_location: Some(record.location),
                        node_count: None,
                        failed_because: record.failed_because,
                        capture_devices_whose_access_was_never_asked_for: Vec::new(),
                        project_action_under_way: None,
                    },
                    Ok(StreamRecordAsRead::RecordedByAnEarlierRuntime(earlier)) => {
                        OpenProjectListing {
                            state: OpenProjectListingState::Failed,
                            condition: the_condition_of_a_stream(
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
                            stream_location: None,
                            node_count: None,
                            capture_devices_whose_access_was_never_asked_for: Vec::new(),
                            project_action_under_way: None,
                            stream_time_held: false,
                        }
                    }
                    Err(unreadable) => {
                        tracing::warn!("{unreadable}; it is left out of the stream listing");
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
        self.show_the_streams_actions_under_way_prepare(&mut listings);
        listings.sort_by(|first, second| first.project_id.cmp(&second.project_id));
        listings
    }

    // =========================================================================
    // Helpers
    // =========================================================================

    pub(super) fn stream_records(&self) -> Option<&StreamRecordsInTheStateDirectory> {
        self.project_actions.stream_records.get().map(Arc::as_ref)
    }

    pub(super) fn stream_record_of_the_id(
        &self,
        project_id: &str,
    ) -> Result<Option<StreamRecordAsRead>> {
        match self.stream_records() {
            Some(stream_records) => Ok(stream_records.read(project_id)?),
            None => Ok(None),
        }
    }

    /// The record of `project_id` this runtime writes, refused naming why a
    /// record an earlier runtime wrote is failed.
    pub(super) fn current_stream_record_of_the_id(
        &self,
        project_id: &str,
    ) -> Result<Option<StreamRecord>> {
        match self.stream_record_of_the_id(project_id)? {
            Some(StreamRecordAsRead::Current(record)) => Ok(Some(record)),
            Some(StreamRecordAsRead::RecordedByAnEarlierRuntime(earlier)) => {
                Err(Error::Runtime(format!(
                    "the project `{project_id}` is failed: {}",
                    earlier.failed_because()
                )))
            }
            None => Ok(None),
        }
    }

    /// Change the record of the stream `project_id` with `edit` when there is
    /// one, refused when the runtime records no stream.
    pub(super) fn change_the_record_of_the_stream(
        &self,
        project_id: &str,
        edit: impl FnOnce(&mut StreamRecord),
    ) -> Result<()> {
        match self.stream_records() {
            Some(stream_records) => stream_records.change_the_record(project_id, edit).map(drop),
            None => Err(Error::Configuration(format!(
                "the project `{project_id}` was not recorded: this runtime records no stream"
            ))),
        }
    }

    pub(super) fn a_stream_this_runtime_does_not_hold(&self, project_id: &str) -> Error {
        Error::NotFound(format!(
            "no stream with the id `{project_id}` is loaded or recorded in this runtime. Loaded: \
             {}. Recorded: {}",
            self.loaded_project_ids_listed_for_a_refusal(),
            self.recorded_project_ids_listed_for_a_refusal()
        ))
    }

    pub(super) fn recorded_project_ids_listed_for_a_refusal(&self) -> String {
        let recorded_ids: Vec<String> = self
            .stream_records()
            .map(|stream_records| {
                stream_records
                    .read_every()
                    .into_iter()
                    .filter_map(|read| read.ok())
                    .map(|read| match read {
                        StreamRecordAsRead::Current(record) => match record.listing_state() {
                            OpenProjectListingState::Running => record.project_id,
                            state => format!("{} ({state})", record.project_id),
                        },
                        StreamRecordAsRead::RecordedByAnEarlierRuntime(earlier) => format!(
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

    /// The record of the stream at `stream_location`, its project and stream asset, when one
    /// is recorded, wherever the project sat when it was.
    pub(super) fn the_record_of_the_stream_at(
        &self,
        stream_records: &StreamRecordsInTheStateDirectory,
        stream_location: &ProjectLocation,
    ) -> Option<StreamRecord> {
        stream_records
            .read_every()
            .into_iter()
            .find_map(|read| match read {
                Ok(StreamRecordAsRead::Current(record))
                    if record.location.is_the_same_stream_as(stream_location) =>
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
    ) -> Vec<StreamRecord> {
        self.ids_of_every_record_of_the_project(project_directory)
            .iter()
            .filter_map(|project_id| {
                self.current_stream_record_of_the_id(project_id)
                    .ok()
                    .flatten()
            })
            .collect()
    }
}

/// The condition of the stream `record` records, not loaded: its failure as its record says.
fn the_condition_of_a_stream_recorded_not_loaded(
    record: &StreamRecord,
) -> ProjectConditionOnTheWire {
    the_condition_of_a_stream(
        ProjectLoadOnTheWire::NotLoaded,
        record.failure().as_ref().map(ProjectFailure::diagnostic),
        Vec::new(),
    )
}
