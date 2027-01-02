// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use parking_lot::Mutex;
use streamlib_node_schema::cast_exposed_name_to_url_safe;
use streamlib_project_repository::ProjectTransactionAuthor;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    AddRecordingMarkerToolResult, StartRecordingToolResult, StopRecordingToolResult,
    WhyARecordingEndedOnTheWire,
};

use super::performance_recorder_of_one_project::{
    NodeAsItsProjectNamesIt, PerformanceRecorderOfOneProject,
};
use super::performance_recording_written_to_its_file::{
    PerformanceRecordingWrittenToItsFile, WhatARecordingAsksTheSystem,
};
use super::processes_of_the_project::what_a_process_uses;
use super::questions_of_a_saved_recording::TraceProcessorFound;
use super::readings_of_the_graphics_card::ReadsTheGraphicsCard;
use super::saved_performance_recordings::{SavedPerformanceRecordings, WhatARecordingIsOf};
use super::threads_of_the_project_on_their_cores::what_sees_a_thread_here;
use crate::core::graph::NodeRunId;
use crate::core::media_clock::MediaClock;
use crate::core::{Error, Result};

/// Every project's recorder and every recording this runtime made.
#[derive(Debug, Default)]
pub(crate) struct PerformanceRecordingsOfThisRuntime {
    recorder_of_each_project: Mutex<BTreeMap<String, Arc<PerformanceRecorderOfOneProject>>>,
    recordings_made: Mutex<RecordingsMadeByThisRuntime>,
    /// The recordings in the directory the host handed this runtime.
    saved: OnceLock<Arc<SavedPerformanceRecordings>>,
    asks_the_system: WhatARecordingAsksTheSystem,
}

#[derive(Debug, Default)]
struct RecordingsMadeByThisRuntime {
    by_id: BTreeMap<String, Arc<PerformanceRecordingWrittenToItsFile>>,
    /// Set as the runtime ends the recordings under way, so none starts after that.
    the_runtime_is_shutting_down: bool,
}

impl PerformanceRecordingsOfThisRuntime {
    /// Recordings that see each thread that runs a node go on a core and off it, where the
    /// platform lets them, and read what its process uses.
    pub(crate) fn that_ask_the_system() -> Self {
        Self {
            asks_the_system: WhatARecordingAsksTheSystem {
                begins_to_see_a_thread: what_sees_a_thread_here(),
                reads_what_a_process_uses: Some(what_a_process_uses),
            },
            ..Self::default()
        }
    }

    /// Save each recording in `directory`, and have `trace_processor` answer questions of it; a
    /// second call is refused.
    pub(crate) fn save_each_in(
        &self,
        directory: PathBuf,
        trace_processor: TraceProcessorFound,
    ) -> Result<()> {
        self.saved
            .set(Arc::new(SavedPerformanceRecordings::in_the_directory(
                directory,
                trace_processor,
            )))
            .map_err(|_| {
                Error::Configuration(
                    "this runtime was handed a directory to save recordings in already".to_owned(),
                )
            })
    }

    /// The recordings in the directory the host handed this runtime; refused before it does.
    pub(crate) fn saved(&self) -> Result<Arc<SavedPerformanceRecordings>> {
        self.saved.get().cloned().ok_or_else(|| {
            Error::Configuration(
                "this runtime was handed no directory to save recordings in".to_owned(),
            )
        })
    }

    /// The recorder of the project `project_id`, the same across the project's loads. What a closed
    /// project did more than an hour ago is let go of.
    pub(crate) fn recorder_of_the_project(
        &self,
        project_id: &str,
    ) -> Arc<PerformanceRecorderOfOneProject> {
        let mut recorder_of_each_project = self.recorder_of_each_project.lock();
        let now_ns = MediaClock::now().as_nanos() as u64;
        for recorder in recorder_of_each_project.values() {
            recorder.past_hour().let_go_of_what_is_old(now_ns);
        }
        Arc::clone(
            recorder_of_each_project
                .entry(project_id.to_owned())
                .or_default(),
        )
    }

    /// Record the project `what_it_is_of` names into a new file for `at_most`, or the longest
    /// the limits allow when `None`, each node named as `name_of_the_node` answers as it starts.
    /// `reads_the_graphics_card` is asked for the card's figures once a second, where there is one.
    /// Refused while the project is recorded already, for no time or longer than the longest, and
    /// while the disk is nearly full.
    pub(crate) fn start_a_recording_of_the_project(
        &self,
        what_it_is_of: WhatARecordingIsOf,
        reads_the_graphics_card: Option<Box<dyn ReadsTheGraphicsCard>>,
        at_most: Option<Duration>,
        name_of_the_node: impl Fn(&NodeRunId) -> Option<NodeAsItsProjectNamesIt>,
    ) -> Result<StartRecordingToolResult> {
        let saved = self.saved()?;
        let longest = Duration::from_secs(saved.limits().longest_seconds.into());
        let project_id = what_it_is_of.project_id.clone();
        let counts_graphics_work = what_it_is_of.counts_graphics_work;
        let counts_each_mesh = what_it_is_of.counts_each_mesh;
        let counts_shader_numbers = what_it_is_of.counts_shader_numbers;
        let at_most = at_most.unwrap_or(longest);
        if at_most.is_zero() || at_most > longest {
            return Err(Error::Configuration(format!(
                "a recording records for 1 to {} seconds, not {}",
                longest.as_secs(),
                at_most.as_secs()
            )));
        }
        let mut recordings_made = self.recordings_made.lock();
        if recordings_made.the_runtime_is_shutting_down {
            return Err(Error::Runtime(format!(
                "the project `{project_id}` is not recorded: this runtime is shutting down"
            )));
        }
        if let Some(under_way) = recordings_made
            .by_id
            .values()
            .find(|recording| recording.project_id == project_id && recording.is_under_way())
        {
            return Err(Error::Configuration(format!(
                "the project `{project_id}` is being recorded already, by the recording `{}`",
                under_way.recording_id
            )));
        }
        let recording_id = an_id_for_a_recording_of(&what_it_is_of.comp_name);
        let recorder = self.recorder_of_the_project(&project_id);
        recorder.name_each_node_anew(name_of_the_node);
        let recording = PerformanceRecordingWrittenToItsFile::start(
            recording_id.clone(),
            what_it_is_of,
            reads_the_graphics_card,
            self.asks_the_system,
            recorder,
            saved,
            at_most,
        )?;
        let started = StartRecordingToolResult {
            recording_id: recording_id.clone(),
            project_id,
            path: recording.path.clone(),
            ends_by_itself_after_seconds: at_most.as_secs() as u32,
            counts_graphics_work,
            counts_each_mesh,
            counts_shader_numbers,
        };
        recordings_made.by_id.insert(recording_id, recording);
        Ok(started)
    }

    /// Stop the recording `recording_id` when it is still under way, and answer it saved: the
    /// same answer for one that ended by itself.
    pub(crate) fn stop_the_recording(&self, recording_id: &str) -> Result<StopRecordingToolResult> {
        self.recording_made(recording_id)?
            .end_and_wait_until_it_is_saved(WhyARecordingEndedOnTheWire::Stopped)
    }

    fn recording_made(
        &self,
        recording_id: &str,
    ) -> Result<Arc<PerformanceRecordingWrittenToItsFile>> {
        self.recordings_made
            .lock()
            .by_id
            .get(recording_id)
            .cloned()
            .ok_or_else(|| {
                Error::NotFound(format!(
                    "this runtime made no recording `{recording_id}` since it started"
                ))
            })
    }

    /// Add the marker `name`, by `author`, to the recording `recording_id` as of now; refused for a
    /// blank name and for one that ended.
    pub(crate) fn add_a_marker_to(
        &self,
        recording_id: &str,
        name: &str,
        author: &ProjectTransactionAuthor,
    ) -> Result<AddRecordingMarkerToolResult> {
        let name = name.trim();
        if name.is_empty() || author.name.trim().is_empty() {
            return Err(Error::Configuration(
                "a marker of a recording, and its author, each need a name that is not blank"
                    .to_owned(),
            ));
        }
        let Some(after_ns) = self
            .recording_made(recording_id)?
            .add_a_marker(name, author)
        else {
            return Err(Error::Configuration(format!(
                "the recording `{recording_id}` ended already, or is too far behind to take a \
                 marker, so nothing marks it"
            )));
        };
        Ok(AddRecordingMarkerToolResult {
            recording_id: recording_id.to_owned(),
            name: name.to_owned(),
            after_ns,
        })
    }

    /// End every recording still under way as the runtime shuts down, each saved, and start no more.
    pub(crate) fn end_every_recording_as_the_runtime_shuts_down(&self) {
        let recordings: Vec<_> = {
            let mut recordings_made = self.recordings_made.lock();
            recordings_made.the_runtime_is_shutting_down = true;
            recordings_made.by_id.values().cloned().collect()
        };
        for recording in recordings {
            // A recording's own thread logs why it could not be saved.
            let _ = recording
                .end_and_wait_until_it_is_saved(WhyARecordingEndedOnTheWire::RuntimeShutDown);
        }
    }
}

/// An id no other recording has, for one of a comp called `comp_name`.
pub(super) fn an_id_for_a_recording_of(comp_name: &str) -> String {
    format!(
        "{}-{}",
        cast_exposed_name_to_url_safe(comp_name).unwrap_or_else(|_| "project".into()),
        cuid2::create_id()
    )
}
