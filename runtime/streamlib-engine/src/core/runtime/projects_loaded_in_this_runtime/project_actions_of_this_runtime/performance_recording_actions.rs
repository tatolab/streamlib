// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use streamlib_project_repository::ProjectTransactionAuthor;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    AddRecordingMarkerToolResult, PackageOfARecording, StartRecordingToolResult,
    StopRecordingToolResult,
};

use super::*;
use crate::core::NodeDescriptor;
use crate::core::compiler::compiler_ops::shader_node_island::the_names_of_the_shader_nodes_joined_on;
use crate::core::descriptors::NodeClassImportPath;
use crate::core::graph::WhatTheLinksIntoAnInputFeed;
use crate::core::graph::input_values::the_values_of_the_inputs_no_link_feeds;
use crate::core::nodes::InstalledModuleOfANodeType;
use crate::core::performance_recording::{
    GraphicsWorkToCount, InputValuesOfANodeAsARecordingBegan, NodeAsItsProjectNamesIt,
    SavedPerformanceRecordings, WhatARecordingIsOf,
};

impl Runner {
    /// Record the loaded project `project_id` from now on into a new file in the directory
    /// [`Runner::set_performance_recordings_directory`] was handed, for `seconds` or the longest a
    /// recording may be. Refused for a project that is not loaded or is recorded already, and for
    /// `seconds` out of range. What `graphics_work` says of the card's work is counted where the
    /// graphics device counts any.
    pub fn start_recording(
        &self,
        project_id: &str,
        seconds: Option<u32>,
        graphics_work: GraphicsWorkToCount,
    ) -> Result<StartRecordingToolResult> {
        let loaded = self.loaded_project_of_the_id(project_id)?;
        let engine = &self.engine_resources_shared_by_every_project;
        let comp_name = loaded.display_name();
        let mut node_types_placed = HashSet::new();
        let (nodes, name_of_each_node) = loaded.compiler.scope_reading(|graph| {
            let fed_by_input = WhatTheLinksIntoAnInputFeed::of_each_input_of(graph);
            graph
                .traversal()
                .v(())
                .iter()
                .map(|node| {
                    node_types_placed.insert(node.node_type.clone());
                    let as_it_begins = InputValuesOfANodeAsARecordingBegan {
                        node_id: node.node_uuid.to_string(),
                        node: node.display_name.clone(),
                        input_values: the_values_of_the_inputs_no_link_feeds(
                            graph,
                            node,
                            &fed_by_input,
                        ),
                    };
                    let named = NodeAsItsProjectNamesIt {
                        node_name: node.display_name.clone(),
                        shader_nodes_joined_on_it: the_names_of_the_shader_nodes_joined_on(
                            graph, &node.id,
                        ),
                    };
                    (as_it_begins, (node.id.clone(), named))
                })
                .unzip::<_, _, Vec<_>, HashMap<_, _>>()
        });
        let packages = (!loaded
            .node_interpreter_launch_record
            .its_installed_modules_could_not_be_read())
        .then(|| {
            packages_declaring_any_of(
                &node_types_placed,
                loaded
                    .node_types_this_project_resolves()
                    .node_types_installed_modules_declare(),
            )
        });
        let graphics_work = graphics_work
            .counted_by_a_card_that(engine.the_graphics_device_counts_the_work_of_passes());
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
            packages,
            counts_graphics_work: graphics_work.each_pass,
            counts_each_mesh: graphics_work.each_mesh,
            counts_shader_numbers: graphics_work.shader_numbers,
            nodes,
        };
        loaded.log_route().run_entered(|| {
            engine
                .performance_recordings
                .start_a_recording_of_the_project(
                    what_it_is_of,
                    Some(engine.reads_the_graphics_card_for_a_recording()),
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

    /// Add the marker `name`, by `author`, to the recording `recording_id` as of now. Refused for a
    /// blank name, and for a recording that ended or that this runtime did not make.
    pub fn add_a_marker_to_the_recording(
        &self,
        recording_id: &str,
        name: &str,
        author: &ProjectTransactionAuthor,
    ) -> Result<AddRecordingMarkerToolResult> {
        self.engine_resources_shared_by_every_project
            .performance_recordings
            .add_a_marker_to(recording_id, name, author)
    }

    /// Record that `author` made the edit `words` describes to the project in `project_directory`,
    /// which took effect at `took_effect_at`, in each recording under way of a comp the edit may
    /// reach: one of that project, or of one that holds it as an import.
    pub fn record_an_edit_of_the_project_in(
        &self,
        project_directory: &Path,
        words: &str,
        author: &ProjectTransactionAuthor,
        took_effect_at: Instant,
    ) {
        for loaded in self.every_loaded_project() {
            let recorder = loaded.performance_recorder();
            if recorder.a_recording_is_under_way()
                && is_in_the_directory(project_directory, loaded.project_directory())
            {
                recorder.record_an_edit(words, author, took_effect_at);
            }
        }
    }

    /// Every recording in the directory [`Runner::set_performance_recordings_directory`] was
    /// handed; refused for a runtime never handed one.
    pub fn saved_performance_recordings(&self) -> Result<Arc<SavedPerformanceRecordings>> {
        self.engine_resources_shared_by_every_project
            .performance_recordings
            .saved()
    }
}

/// Each package that declares any of `node_types`, by name.
fn packages_declaring_any_of(
    node_types: &HashSet<NodeClassImportPath>,
    installed: Vec<(NodeDescriptor, InstalledModuleOfANodeType)>,
) -> Vec<PackageOfARecording> {
    installed
        .into_iter()
        .filter(|(descriptor, _)| node_types.contains(&descriptor.node_class_import_path))
        .map(|(_, module)| {
            let package = PackageOfARecording {
                name: module.distribution,
                version: module.distribution_version,
                commit: module.distribution_commit,
                changed_since_its_commit: module.distribution_changed_since_its_commit,
                folder: module.distribution_folder,
            };
            (package.name.clone(), package)
        })
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .collect()
}
