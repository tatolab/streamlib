// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    StartRecordingToolResult, StopRecordingToolResult,
};

use super::*;
use crate::core::performance_recording::{SavedPerformanceRecordings, WhatARecordingIsOf};

impl Runner {
    /// Record the loaded project `project_id` from now on into a new file in the directory
    /// [`Runner::set_performance_recordings_directory`] was handed, for `seconds` or the longest a
    /// recording may be. Refused for a project that is not loaded or is recorded already, and for
    /// `seconds` out of range.
    pub fn start_recording(
        &self,
        project_id: &str,
        seconds: Option<u32>,
    ) -> Result<StartRecordingToolResult> {
        let loaded = self.loaded_project_of_the_id(project_id)?;
        let engine = &self.engine_resources_shared_by_every_project;
        let comp_name = loaded.display_name();
        let what_it_is_of = WhatARecordingIsOf {
            project_id: project_id.to_owned(),
            project_name: TatolabProjectFile::read_from_project_directory(
                loaded.project_directory(),
            )
            .map_or_else(|_| comp_name.clone(), |project_file| project_file.name),
            comp_name,
            beat: loaded
                .runtime_context
                .lock()
                .as_ref()
                .map(|started| started.project_clock.beat()),
            graphics_device: engine.graphics_device_a_recording_names(),
        };
        let name_of_each_node: HashMap<_, _> = loaded.compiler.scope(|graph, _tx| {
            graph
                .traversal()
                .v(())
                .iter()
                .map(|node| (node.id.clone(), node.display_name.clone()))
                .collect()
        });
        loaded.log_route().run_entered(|| {
            engine
                .performance_recordings
                .start_a_recording_of_the_project(
                    what_it_is_of,
                    seconds.map(|seconds| Duration::from_secs(seconds.into())),
                    |node_run_id| name_of_each_node.get(node_run_id).cloned(),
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

    /// Every recording in the directory [`Runner::set_performance_recordings_directory`] was
    /// handed; refused for a runtime never handed one.
    pub fn saved_performance_recordings(&self) -> Result<Arc<SavedPerformanceRecordings>> {
        self.engine_resources_shared_by_every_project
            .performance_recordings
            .saved()
    }
}
