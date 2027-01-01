// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the engine reports about itself, and what its host hands it after construction.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::DescribeRuntimeToolResult;
use streamlib_runtime_client_contract::streamlib_runtime_directory::StreamlibRuntimeDirectory;

use crate::core::runtime::MachineName;
use crate::core::runtime::RuntimeUniqueId;
use crate::core::{Error, Result};
use crate::iceoryx2::Iceoryx2Node;

use super::{CreatedProjectFirstCommit, Runner};
use crate::core::compiler::compiler_ops::extension_code_checked_against_the_kit::{
    ExtensionCodeCheck, ExtensionCodeCheckers, ExtensionSdkKitTemplate,
};

#[cfg(target_os = "macos")]
use crate::apple::camera_extension_activation::tato_studio_camera_state;

/// Tato Studio Camera is a macOS Camera Extension, so no other runtime carries it.
#[cfg(not(target_os = "macos"))]
fn tato_studio_camera_state()
-> streamlib_runtime_client_contract::local_api_wire_contract::TatoStudioCameraStateOnTheWire {
    streamlib_runtime_client_contract::local_api_wire_contract::TatoStudioCameraStateOnTheWire::NotCarried
}

impl Runner {
    /// Unique identifier for this runtime instance.
    pub fn runtime_id(&self) -> &RuntimeUniqueId {
        &self.engine_resources_shared_by_every_project.runtime_id
    }

    /// The name this machine is addressed by, the first part of
    /// `<machine>/<project id>/<node>/<port>`.
    pub fn machine_name(&self) -> &MachineName {
        &self.engine_resources_shared_by_every_project.machine_name
    }

    /// The active segment of the runtime's own log, `None` when it keeps none.
    pub fn runtime_own_log_path(&self) -> Option<&std::path::Path> {
        self.engine_resources_shared_by_every_project
            .runtime_own_log
            .as_ref()
            .and_then(|runtime_own_log| runtime_own_log.jsonl_log_path())
    }

    /// This runtime's version, build id, monotonic uptime, the folder its own log is written to,
    /// its machine's name and Tato Studio Camera's state.
    pub fn describe_this_runtime(&self) -> DescribeRuntimeToolResult {
        let engine_resources = &self.engine_resources_shared_by_every_project;
        DescribeRuntimeToolResult {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            build_id: crate::core::helper_process_transport::ENGINE_BUILD_ID.to_owned(),
            up_for_ms: u64::try_from(
                engine_resources
                    .instant_this_engine_started
                    .elapsed()
                    .as_millis(),
            )
            .unwrap_or(u64::MAX),
            runtime_log_directory: self
                .runtime_own_log_path()
                .and_then(std::path::Path::parent)
                .map(std::path::Path::to_path_buf),
            machine: self.machine_name().name().to_owned(),
            tato_studio_camera: tato_studio_camera_state(),
        }
    }

    /// The runtime directory this runtime resolved as it was built.
    pub fn runtime_directory(&self) -> &StreamlibRuntimeDirectory {
        &self
            .engine_resources_shared_by_every_project
            .runtime_directory
    }

    /// This runtime's iceoryx2 node.
    pub fn iceoryx2_node(&self) -> &Iceoryx2Node {
        &self.engine_resources_shared_by_every_project.iceoryx2_node
    }

    /// The engine's tokio runtime handle, which a host serving this runtime's
    /// local API runs it on.
    pub fn tokio_handle(&self) -> tokio::runtime::Handle {
        self.engine_resources_shared_by_every_project
            .tokio_runtime_variant
            .handle()
    }

    /// How many kernels the driver still builds, `bound` from now, for projects
    /// that closed without waiting on them. A host about to end its process
    /// while one does ends it at once, for a build cannot be cut short and
    /// dropping the engine waits on it.
    pub fn how_many_kernel_builds_of_closed_projects_still_run_after(
        &self,
        bound: std::time::Duration,
    ) -> usize {
        self.engine_resources_shared_by_every_project
            .kernel_builds_left_running
            .how_many_still_run_after(bound)
    }

    /// Let go of the process's logging now, for a caller about to leave this
    /// engine alive rather than drop it: its queued records are written, and
    /// fds 1 and 2 are handed back once no other engine holds them.
    pub fn let_go_of_the_process_logging(&self) {
        self.engine_resources_shared_by_every_project
            .process_logging_pathway_hold
            .let_go();
    }

    pub fn set_node_interpreter_lend_directory(&self, lend_directory: PathBuf) -> Result<()> {
        self.engine_resources_shared_by_every_project
            .node_interpreter_lend_directory
            .set(lend_directory)
    }

    /// Hand this runtime the uv it makes every project's `.venv` with — the
    /// runtime unit's own. The host calls it once, before any load; a second
    /// call is refused. A runtime never handed one records failed every project
    /// whose venv needs making.
    pub fn set_runtime_unit_uv_executable(&self, runtime_unit_uv: PathBuf) -> Result<()> {
        self.engine_resources_shared_by_every_project
            .runtime_unit_uv_executable
            .set(runtime_unit_uv)
    }

    /// Hand this runtime where it keeps the history of the core project its runtime unit
    /// carries, outside the unit, which a package may install read-only. The host calls it
    /// once, before any load; a second call is refused. A runtime never handed one keeps it in
    /// the core project's own `.tatolab/`, as every other project's.
    pub fn set_core_project_history_directory(
        &self,
        core_project_history_directory: PathBuf,
    ) -> Result<()> {
        self.engine_resources_shared_by_every_project
            .core_project_history_directory
            .set(core_project_history_directory)
    }

    /// Where the history of the core project the runtime unit carries is kept, when the host
    /// handed one.
    pub fn the_core_project_history_directory(&self) -> Option<PathBuf> {
        self.engine_resources_shared_by_every_project
            .core_project_history_directory
            .get()
            .map(Path::to_path_buf)
    }

    /// Hand this runtime the directory it saves each performance recording in, made as the first
    /// one starts, and Perfetto's `trace_processor_shell`, which answers questions of a saved one,
    /// or why there is none. The host calls it once; a second call is refused. A runtime never
    /// handed one refuses to record.
    pub fn set_performance_recordings_directory(
        &self,
        performance_recordings_directory: PathBuf,
        trace_processor: std::result::Result<PathBuf, String>,
    ) -> Result<()> {
        self.engine_resources_shared_by_every_project
            .performance_recordings
            .save_each_in(performance_recordings_directory, trace_processor)
    }

    /// Hand this runtime the programs and the kit it checks a project's views and controls
    /// with, as the host found them. The host calls it once, before any check; a second call is
    /// refused. A runtime never handed them answers each such check not checked.
    pub fn set_extension_code_checkers(&self, checkers: ExtensionCodeCheckers) -> Result<()> {
        self.engine_resources_shared_by_every_project
            .extension_code_checkers
            .set(checkers)
            .map_err(Error::Configuration)
    }

    /// Check the own views and `node_ui` folder of the project at `project_directory` that
    /// `paths` reach, each a path in the project, or every one when `paths` is `None`, against
    /// the first extension SDK kit found: the runtime unit's, its starter's, then the
    /// project's installed one. Blocks while the programs run.
    pub fn check_a_projects_extension_code(
        &self,
        project_directory: &Path,
        paths: Option<&[String]>,
    ) -> ExtensionCodeCheck {
        let resources = &self.engine_resources_shared_by_every_project;
        resources
            .extension_code_checkers
            .check_a_projects_extension_code(
                project_directory,
                paths,
                resources.node_interpreter_lend_directory.get(),
            )
    }

    /// The template `template_file` in the first extension SDK kit found for the project at
    /// `project_directory`, looked for as [`Runner::check_a_projects_extension_code`] looks, or
    /// why there is none.
    pub fn a_template_from_the_extension_sdk_kit(
        &self,
        project_directory: &Path,
        template_file: &str,
    ) -> std::result::Result<ExtensionSdkKitTemplate, String> {
        let resources = &self.engine_resources_shared_by_every_project;
        resources.extension_code_checkers.a_template_from_the_kit(
            project_directory,
            template_file,
            resources.node_interpreter_lend_directory.get(),
        )
    }

    /// Hand this runtime what commits a project [`Runner::create_project`] wrote as the first
    /// commit of its history. The host calls it once, before any load; a second call is
    /// refused. A runtime never handed one creates projects with no history, which the
    /// project's first transaction starts.
    pub fn set_created_project_first_commit(
        &self,
        created_project_first_commit: CreatedProjectFirstCommit,
    ) -> Result<()> {
        self.engine_resources_shared_by_every_project
            .created_project_first_commit
            .set(created_project_first_commit)
            .map_err(|_| {
                Error::Configuration(
                    "this runtime was already handed what commits a created project; it is \
                     handed once"
                        .to_string(),
                )
            })
    }

    /// Record each move of a project's first-party packages to this runtime's version in
    /// `history`, in place of the one handed before.
    pub fn record_first_party_package_moves_in(
        &self,
        history: Arc<dyn crate::core::runtime::ProjectHistoryRecordingFirstPartyPackageMoves>,
    ) {
        *self
            .engine_resources_shared_by_every_project
            .project_history_recording_first_party_package_moves
            .lock() = Some(history);
    }

    /// Commit the project the scaffold wrote into `project_directory` as its history's first
    /// commit, with what the host handed; nothing without it.
    pub(crate) fn commit_the_first_revision_of_a_created_project(
        &self,
        project_directory: &Path,
    ) -> Result<()> {
        match self
            .engine_resources_shared_by_every_project
            .created_project_first_commit
            .get()
        {
            Some(created_project_first_commit) => created_project_first_commit(project_directory)
                .map_err(|not_committed| {
                    Error::Runtime(format!(
                        "the project in {} was written, and its first commit was not: \
                         {not_committed}",
                        project_directory.display()
                    ))
                }),
            None => Ok(()),
        }
    }

    /// Offer every node the native service `offer` names, started at its first
    /// lease. The host offers each service once; a second offer of one name is
    /// refused.
    pub fn offer_shared_native_service(
        &self,
        offer: crate::core::shared_native_services::SharedNativeServiceOffer,
    ) -> Result<()> {
        self.engine_resources_shared_by_every_project
            .shared_native_services
            .offer(offer)
    }
}
