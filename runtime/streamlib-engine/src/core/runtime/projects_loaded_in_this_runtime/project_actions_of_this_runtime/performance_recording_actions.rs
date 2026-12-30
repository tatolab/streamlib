// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    StartRecordingToolResult, StopRecordingToolResult,
};
use streamlib_runtime_client_contract::tatolab_state_directory::TatolabStateDirectory;

use super::*;

impl Runner {
    /// Record the loaded project `project_id` from now on into a new file in the machine's
    /// recordings directory, for `seconds` or the longest a recording may be. Refused for a
    /// project that is not loaded or is recorded already, and for `seconds` out of range.
    pub fn start_recording(
        &self,
        project_id: &str,
        seconds: Option<u32>,
    ) -> Result<StartRecordingToolResult> {
        let loaded = self.loaded_project_of_the_id(project_id)?;
        let recordings_directory = TatolabStateDirectory::resolve()
            .map_err(|refusal| Error::Runtime(refusal.to_string()))?
            .recordings_directory();
        loaded.log_route().run_entered(|| {
            self.engine_resources_shared_by_every_project
                .performance_recordings
                .start_a_recording_of_the_project(
                    project_id,
                    &loaded.display_name(),
                    &recordings_directory,
                    seconds.map(|seconds| Duration::from_secs(seconds.into())),
                )
        })
    }

    /// Stop the recording `recording_id` when it is still under way, and answer it saved.
    /// Refused for a recording this runtime did not make since it started.
    pub fn stop_recording(&self, recording_id: &str) -> Result<StopRecordingToolResult> {
        self.engine_resources_shared_by_every_project
            .performance_recordings
            .stop_the_recording(recording_id)
    }
}
