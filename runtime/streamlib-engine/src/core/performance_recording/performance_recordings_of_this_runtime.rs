// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use streamlib_node_schema::cast_exposed_name_to_url_safe;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    LONGEST_RECORDING_SECONDS, StartRecordingToolResult, StopRecordingToolResult,
    WhyARecordingEndedOnTheWire,
};
use streamlib_runtime_client_contract::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;

use super::perfetto_trace_encoding::ProjectNamedInItsRecording;
use super::performance_recorder_of_one_project::PerformanceRecorderOfOneProject;
use super::performance_recording_written_to_its_file::PerformanceRecordingWrittenToItsFile;
use crate::core::graph::NodeRunId;
use crate::core::{Error, Result};

/// The longest one recording records for.
const LONGEST_PERFORMANCE_RECORDING: Duration =
    Duration::from_secs(LONGEST_RECORDING_SECONDS as u64);

/// The extension of a recording's file, which Perfetto opens.
const RECORDING_FILE_EXTENSION: &str = "pftrace";

/// Every project's recorder and every recording this runtime made.
#[derive(Debug, Default)]
pub(crate) struct PerformanceRecordingsOfThisRuntime {
    recorder_of_each_project: Mutex<BTreeMap<String, Arc<PerformanceRecorderOfOneProject>>>,
    recordings_made: Mutex<RecordingsMadeByThisRuntime>,
}

#[derive(Debug, Default)]
struct RecordingsMadeByThisRuntime {
    by_id: BTreeMap<String, Arc<PerformanceRecordingWrittenToItsFile>>,
    /// Set as the runtime ends the recordings under way, so none starts after that.
    the_runtime_is_shutting_down: bool,
}

impl PerformanceRecordingsOfThisRuntime {
    /// The recorder of the project `project_id`, the same across the project's loads.
    pub(crate) fn recorder_of_the_project(
        &self,
        project_id: &str,
    ) -> Arc<PerformanceRecorderOfOneProject> {
        Arc::clone(
            self.recorder_of_each_project
                .lock()
                .entry(project_id.to_owned())
                .or_default(),
        )
    }

    /// Record the project `project_id`, shown as `display_name`, into a new file in
    /// `recordings_directory` for `at_most`, or [`LONGEST_PERFORMANCE_RECORDING`] when `None`,
    /// each node named as `name_of_the_node` answers as it starts.
    /// Refused while the project is recorded already, and for no time or longer than the longest.
    pub(crate) fn start_a_recording_of_the_project(
        &self,
        project_id: &str,
        display_name: &str,
        recordings_directory: &Path,
        at_most: Option<Duration>,
        name_of_the_node: impl Fn(&NodeRunId) -> Option<String>,
    ) -> Result<StartRecordingToolResult> {
        let at_most = at_most.unwrap_or(LONGEST_PERFORMANCE_RECORDING);
        if at_most.is_zero() || at_most > LONGEST_PERFORMANCE_RECORDING {
            return Err(Error::Configuration(format!(
                "a recording records for 1 to {} seconds, not {}",
                LONGEST_PERFORMANCE_RECORDING.as_secs(),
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
        create_an_owner_only_directory_and_its_missing_parents(recordings_directory).map_err(
            |failure| {
                Error::Runtime(format!(
                    "the recordings directory {} could not be made: {failure}",
                    recordings_directory.display()
                ))
            },
        )?;
        let recording_id = format!(
            "{}-{}",
            cast_exposed_name_to_url_safe(display_name).unwrap_or_else(|_| "project".into()),
            cuid2::create_id()
        );
        let recorder = self.recorder_of_the_project(project_id);
        recorder.name_each_node_anew(name_of_the_node);
        let recording = PerformanceRecordingWrittenToItsFile::start(
            recording_id.clone(),
            ProjectNamedInItsRecording {
                project_id: project_id.to_owned(),
                display_name: display_name.to_owned(),
            },
            recorder,
            recordings_directory.join(format!("{recording_id}.{RECORDING_FILE_EXTENSION}")),
            at_most,
        )?;
        let started = StartRecordingToolResult {
            recording_id: recording_id.clone(),
            project_id: project_id.to_owned(),
            path: recording.path.clone(),
            ends_by_itself_after_seconds: at_most.as_secs() as u32,
        };
        recordings_made.by_id.insert(recording_id, recording);
        Ok(started)
    }

    /// Stop the recording `recording_id` when it is still under way, and answer it saved: the
    /// same answer for one that ended by itself.
    pub(crate) fn stop_the_recording(&self, recording_id: &str) -> Result<StopRecordingToolResult> {
        let recording = self
            .recordings_made
            .lock()
            .by_id
            .get(recording_id)
            .cloned()
            .ok_or_else(|| {
                Error::NotFound(format!(
                    "this runtime made no recording `{recording_id}` since it started"
                ))
            })?;
        recording.end_and_wait_until_it_is_saved(WhyARecordingEndedOnTheWire::Stopped)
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
