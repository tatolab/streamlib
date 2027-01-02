// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use uuid::Uuid;

use streamlib_project_repository::ProjectTransactionAuthor;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    AddRecordingMarkerToolResult, AudioCaptureDeviceKindOnTheWire, AudioCaptureDeviceOnTheWire,
    BeatAsAPresenterFindsIt, DescribeRuntimeToolResult, ListAudioCaptureDevicesToolResult,
    ListSamplesToolResult, ListVideoCaptureDevicesToolResult, LivePerformanceMeasuredOnTheWire,
    PicturesFinishedOnTheWire, ReadNodeContentsToolResult, ReadPastHourToolResult,
    ReadProjectTickToolResult, StartRecordingToolResult, StopRecordingToolResult,
    VideoCaptureDeviceOnTheWire,
};

use crate::core::NodeDescriptor;
use crate::core::compiler::compiler_ops::extension_code_checked_against_the_kit::{
    ExtensionCodeCheck, ExtensionSdkKitTemplate,
};
use crate::core::context::{
    AudioCaptureDevice, AudioCaptureDeviceKind, AudioDeviceBackend, PresentationReported,
    ProjectClockReading, VideoCaptureDevice, VideoDeviceBackend, list_audio_capture_devices,
    probe_audio_device_backend, probe_video_device_backend,
};
use crate::core::descriptors::PinConversion;
use crate::core::error::Result;
use crate::core::live_performance::LivePerformanceLastSent;
use crate::core::nodes::InstalledModuleOfANodeType;
use crate::core::performance_recording::{GraphicsWorkToCount, SavedPerformanceRecordings};
use crate::core::pubsub::LoadedProjectIdentity;
use crate::core::runtime::operations::RuntimeOperations;
use crate::core::runtime::{
    CreateProjectRequest, FinishedPicturesLastSent, MachineName, OpenProjectListing,
    ProjectActionQueued, ProjectCreationQueued, ProjectLifecycleAction, ProjectOpenOrReloadRequest,
    ProjectsToReadOrEdit, Runner,
};

/// What the local API reaches a runtime through: the runtime's description, the
/// project a call names, a project's node catalog, and the project
/// actions.
///
/// `open_project`, `reload_project`, `close_project` and `remove_project` answer at once, their
/// actions running on the project's project action queue; every
/// other call may block on the project table, so the local API calls each from a
/// blocking task.
///
/// Implemented by [`Runner`], and by the control plane's test stubs.
pub trait OperationsOnTheProjectsLoadedInThisRuntime: Send + Sync {
    /// This machine's name, the first part of every address.
    fn this_machines_name(&self) -> &MachineName;

    /// [`Runner::describe_this_runtime`].
    fn describe_this_runtime(&self) -> DescribeRuntimeToolResult;

    /// The audio capture devices this machine's audio backend can open, under
    /// the backend's name, in the order [`list_audio_capture_devices`] lists them.
    fn list_audio_capture_devices(&self) -> Result<ListAudioCaptureDevicesToolResult>;

    /// The cameras this machine's video backend can open, under the backend's name, in the
    /// order an unset `device_id` picks from.
    fn list_video_capture_devices(&self) -> Result<ListVideoCaptureDevicesToolResult>;

    /// The operations on the loaded project `project_id` names. Refused with
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) naming the loaded projects when it is not loaded.
    fn runtime_operations_of_the_project_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Arc<dyn RuntimeOperations>>;

    /// The identity, and so the event topic, of the project `project_id` names as it is loaded now,
    /// with the same [`Error::NotFound`](crate::core::error::Error::NotFound) refusal; a project
    /// loaded again answers a new one.
    fn loaded_project_identity_of_the_project_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<LoadedProjectIdentity>;

    /// Every second of the last minute of the loaded project `project_id` that a viewer last sent
    /// `last_sent` was not sent, beside what it is then last sent; `None` where there is none.
    fn live_performance_of_the_project_since(
        &self,
        project_id: &str,
        last_sent: Option<LivePerformanceLastSent>,
    ) -> Result<Option<(LivePerformanceMeasuredOnTheWire, LivePerformanceLastSent)>>;

    /// The pictures the node of the UUID `node` of the loaded project `project_id` finished in
    /// the last minute that a viewer last sent `last_sent` was not sent, beside what it is then last
    /// sent; `None` where nothing is new.
    fn pictures_finished_since(
        &self,
        project_id: &str,
        node: Uuid,
        last_sent: Option<FinishedPicturesLastSent>,
    ) -> Result<Option<(PicturesFinishedOnTheWire, FinishedPicturesLastSent)>>;

    /// What the loaded project `project_id` did over the past hour, a point every ten seconds, with
    /// that of each of the nodes of the UUIDs `nodes` and of the wires `graph` gives the ids `links`.
    fn past_hour_of_a_project(
        &self,
        project_id: &str,
        nodes: &[Uuid],
        links: &[String],
    ) -> Result<ReadPastHourToolResult>;

    /// What each node of the loaded project `project_id` did in the tick `tick` of its clock, one
    /// of the last minute, after its beat changed `beat_epoch` times.
    fn what_ran_in_the_tick(
        &self,
        project_id: &str,
        tick: i64,
        beat_epoch: u64,
    ) -> Result<ReadProjectTickToolResult>;

    /// What the node of the UUID `node`, of the loaded project `project_id`, holds inside it, as
    /// it last reported.
    fn contents_of_a_node(
        &self,
        project_id: &str,
        node: Uuid,
    ) -> Result<ReadNodeContentsToolResult>;

    /// The node types the project `project_id` names resolves: a loaded project's
    /// native ones, the views its project brings and the ones described in its
    /// own interpreter; a project this runtime lists and has not loaded, held
    /// from its graph document alone, the native ones and the views its project
    /// brings, as none of its node code is read. Refused with
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) naming the
    /// loaded and the recorded projects for a project this runtime does not hold.
    fn node_catalog_of_the_comp_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Vec<NodeDescriptor>>;

    /// The node types described in the own interpreter of the loaded project
    /// `project_id` names that no installed module declares, with the same
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) refusal.
    fn node_types_described_in_the_interpreter_of_the_project_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Vec<NodeDescriptor>>;

    /// The node types installed modules declare in the `tatolab.nodes`
    /// entry points of the loaded project `project_id` names, each with the
    /// distribution declaring it, with the same
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) refusal.
    fn node_types_installed_modules_declare_in_the_comp_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Vec<(NodeDescriptor, InstalledModuleOfANodeType)>>;

    /// The conversion each node type the loaded project `project_id` names resolves states, as
    /// its link verdict reads them, with the same
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) refusal.
    fn pin_conversions_of_the_comp_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Arc<[PinConversion]>>;

    /// Run the project's graph generator `generator` over `promoted_settings` as a fragment
    /// named `fragment_name`, or its own name, in the own interpreter of the loaded comp
    /// `project_id` names, answering the fragment node it is stored as, its nodes and links by
    /// name; refused with the project's own traceback, and as
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) for a project not loaded.
    fn run_a_graph_generator_in_the_interpreter_of_the_comp_a_call_names(
        &self,
        project_id: &str,
        generator: &str,
        fragment_name: Option<&str>,
        promoted_settings: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Value>;

    /// The ids of the loaded projects, in order.
    fn ids_of_the_loaded_projects(&self) -> Vec<String>;

    /// [`Runner::open_project`].
    fn open_project(&self, request: ProjectOpenOrReloadRequest) -> Result<ProjectActionQueued>;

    /// [`Runner::reload_project`].
    fn reload_project(&self, request: ProjectOpenOrReloadRequest) -> Result<ProjectActionQueued>;

    /// [`Runner::close_project`].
    fn close_project(&self, project_directory: &Path) -> Result<ProjectActionQueued>;

    /// [`Runner::make_the_projects_venv_current`].
    fn make_the_projects_venv_current(
        &self,
        project_directory: &Path,
    ) -> Result<ProjectActionQueued>;

    /// [`Runner::create_project`].
    fn create_project(&self, request: CreateProjectRequest) -> Result<ProjectCreationQueued>;

    /// [`Runner::list_samples`].
    fn list_samples(&self) -> ListSamplesToolResult;

    /// [`Runner::describe_project_action`].
    fn describe_project_action(&self, action_id: &str) -> Result<ProjectLifecycleAction>;

    /// [`Runner::cancel_project_action`].
    fn cancel_project_action(&self, action_id: &str) -> Result<ProjectLifecycleAction>;

    /// [`Runner::project_actions_under_way`].
    fn project_actions_under_way(&self) -> Vec<ProjectLifecycleAction>;

    /// [`Runner::listen_for_each_project_action_change`].
    fn listen_for_each_project_action_change(&self) -> tokio::sync::broadcast::Receiver<String>;

    /// [`Runner::forget_the_comp_of_a_deleted_comp_asset`].
    fn forget_the_comp_of_a_deleted_comp_asset(
        &self,
        project: Uuid,
        comp_asset: Uuid,
    ) -> Result<Option<String>>;

    /// [`Runner::remove_project`].
    fn remove_project(&self, project_directory: &Path) -> Result<ProjectActionQueued>;

    /// [`Runner::delete_project`].
    fn delete_project(&self, project_directory: &Path) -> Result<ProjectActionQueued>;

    /// [`Runner::show_the_comp_of_a_comp_asset_under`].
    fn show_the_comp_of_a_comp_asset_under(
        &self,
        project: Uuid,
        comp_asset: Uuid,
        display_name: &str,
    ) -> Option<String>;

    /// [`Runner::load_the_comp_of_a_created_comp_asset`].
    fn load_the_comp_of_a_created_comp_asset(
        &self,
        project_directory: &Path,
        comp_asset: Uuid,
    ) -> Option<ProjectActionQueued>;

    /// [`Runner::bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places`].
    fn bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places(
        &self,
        project_directory: &Path,
    ) -> Option<ProjectActionQueued>;

    /// [`Runner::list_open_projects`].
    fn list_open_projects(&self) -> Vec<OpenProjectListing>;

    /// Whether the project in `project_directory` is open once the actions queued on it have
    /// run, which is when `reload_project` is queued for it and `open_project` refused.
    fn the_project_is_open_once_its_queued_actions_run(&self, project_directory: &Path) -> bool;

    /// [`Runner::the_projects_to_read_or_edit`].
    fn the_projects_to_read_or_edit(
        &self,
        project_ids: &[String],
    ) -> Result<ProjectsToReadOrEdit<'_>>;

    /// [`Runner::set_project_clock_scale`].
    fn set_project_clock_scale(&self, project_id: &str, scale: f64) -> Result<ProjectClockReading>;

    /// [`Runner::set_project_time_held`].
    fn set_project_time_held(&self, project_id: &str, held: bool) -> Result<()>;

    /// [`Runner::report_presentation`].
    fn report_presentation(
        &self,
        project_id: &str,
        presenter: &str,
        presentation: PresentationReported,
    ) -> Result<BeatAsAPresenterFindsIt>;

    /// [`Runner::start_recording`].
    fn start_recording(
        &self,
        project_id: &str,
        seconds: Option<u32>,
        graphics_work: GraphicsWorkToCount,
    ) -> Result<StartRecordingToolResult>;

    /// [`Runner::stop_recording`].
    fn stop_recording(&self, recording_id: &str) -> Result<StopRecordingToolResult>;

    /// [`Runner::add_a_marker_to_the_recording`].
    fn add_a_marker_to_the_recording(
        &self,
        recording_id: &str,
        name: &str,
        author: &ProjectTransactionAuthor,
    ) -> Result<AddRecordingMarkerToolResult>;

    /// [`Runner::record_an_edit_of_the_project_in`].
    fn record_an_edit_of_the_project_in(
        &self,
        project_directory: &Path,
        words: &str,
        author: &ProjectTransactionAuthor,
        took_effect_at: Instant,
    );

    /// [`Runner::saved_performance_recordings`].
    fn saved_performance_recordings(&self) -> Result<Arc<SavedPerformanceRecordings>>;

    /// [`Runner::lock_the_python_requirements_of_the_project_in`].
    fn lock_the_python_requirements_of_the_project_in(
        &self,
        project_directory: &Path,
    ) -> std::result::Result<(), String>;

    /// [`Runner::the_core_nodes_project_directory_this_runtime_carries`].
    fn the_core_nodes_project_directory_this_runtime_carries(&self) -> Option<PathBuf>;

    /// [`Runner::the_core_project_history_directory`].
    fn the_core_project_history_directory(&self) -> Option<PathBuf>;

    /// [`Runner::record_first_party_package_moves_in`].
    fn record_first_party_package_moves_in(
        &self,
        history: Arc<dyn crate::core::runtime::ProjectHistoryRecordingFirstPartyPackageMoves>,
    );

    /// [`Runner::check_a_projects_extension_code`].
    fn check_a_projects_extension_code(
        &self,
        project_directory: &Path,
        paths: Option<&[String]>,
    ) -> ExtensionCodeCheck;

    /// [`Runner::a_template_from_the_extension_sdk_kit`].
    fn a_template_from_the_extension_sdk_kit(
        &self,
        project_directory: &Path,
        template_file: &str,
    ) -> std::result::Result<ExtensionSdkKitTemplate, String>;
}

impl OperationsOnTheProjectsLoadedInThisRuntime for Runner {
    fn this_machines_name(&self) -> &MachineName {
        self.machine_name()
    }

    fn describe_this_runtime(&self) -> DescribeRuntimeToolResult {
        Runner::describe_this_runtime(self)
    }

    fn list_audio_capture_devices(&self) -> Result<ListAudioCaptureDevicesToolResult> {
        audio_capture_devices_on_the_wire(probe_audio_device_backend().as_ref())
    }

    fn list_video_capture_devices(&self) -> Result<ListVideoCaptureDevicesToolResult> {
        video_capture_devices_on_the_wire(probe_video_device_backend().as_ref())
    }

    fn runtime_operations_of_the_project_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Arc<dyn RuntimeOperations>> {
        self.loaded_project_of_the_id(project_id)
            .map(|loaded_project| loaded_project as Arc<dyn RuntimeOperations>)
    }

    fn loaded_project_identity_of_the_project_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<LoadedProjectIdentity> {
        self.loaded_project_of_the_id(project_id)
            .map(|loaded_project| loaded_project.loaded_project_identity().clone())
    }

    fn live_performance_of_the_project_since(
        &self,
        project_id: &str,
        last_sent: Option<LivePerformanceLastSent>,
    ) -> Result<Option<(LivePerformanceMeasuredOnTheWire, LivePerformanceLastSent)>> {
        self.loaded_project_of_the_id(project_id)
            .map(|loaded_project| loaded_project.live_performance_since(last_sent))
    }

    fn pictures_finished_since(
        &self,
        project_id: &str,
        node: Uuid,
        last_sent: Option<FinishedPicturesLastSent>,
    ) -> Result<Option<(PicturesFinishedOnTheWire, FinishedPicturesLastSent)>> {
        self.loaded_project_of_the_id(project_id)
            .map(|loaded_project| loaded_project.pictures_finished_since(node, last_sent))
    }

    fn what_ran_in_the_tick(
        &self,
        project_id: &str,
        tick: i64,
        beat_epoch: u64,
    ) -> Result<ReadProjectTickToolResult> {
        self.loaded_project_of_the_id(project_id)
            .map(|loaded_project| loaded_project.what_ran_in_the_tick(tick, beat_epoch))
    }

    fn contents_of_a_node(
        &self,
        project_id: &str,
        node: Uuid,
    ) -> Result<ReadNodeContentsToolResult> {
        self.loaded_project_of_the_id(project_id)?
            .what_a_node_holds(node)
    }

    fn past_hour_of_a_project(
        &self,
        project_id: &str,
        nodes: &[Uuid],
        links: &[String],
    ) -> Result<ReadPastHourToolResult> {
        self.loaded_project_of_the_id(project_id)
            .map(|loaded_project| loaded_project.past_hour(nodes, links))
    }

    fn node_catalog_of_the_comp_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Vec<NodeDescriptor>> {
        self.the_projects_to_read_or_edit(&[project_id.to_owned()])?
            .node_catalog_of(project_id)
    }

    fn node_types_described_in_the_interpreter_of_the_project_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Vec<NodeDescriptor>> {
        self.loaded_project_of_the_id(project_id).map(|loaded_project| {
            loaded_project
                .node_types_this_project_resolves()
                .descriptors_described_in_this_projects_node_interpreter_no_installed_module_declares()
        })
    }

    fn node_types_installed_modules_declare_in_the_comp_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Vec<(NodeDescriptor, InstalledModuleOfANodeType)>> {
        self.loaded_project_of_the_id(project_id)
            .map(|loaded_project| {
                loaded_project
                    .node_types_this_project_resolves()
                    .node_types_installed_modules_declare()
            })
    }

    fn pin_conversions_of_the_comp_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Arc<[PinConversion]>> {
        self.loaded_project_of_the_id(project_id)
            .map(|loaded_project| {
                loaded_project
                    .node_types_this_project_resolves()
                    .pin_conversions()
            })
    }

    fn run_a_graph_generator_in_the_interpreter_of_the_comp_a_call_names(
        &self,
        project_id: &str,
        generator: &str,
        fragment_name: Option<&str>,
        promoted_settings: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Value> {
        let loaded_project = self.loaded_project_of_the_id(project_id)?;
        let project_environment = loaded_project.project_environment().ok_or_else(|| {
            crate::core::error::Error::Configuration(format!(
                "project `{project_id}` was loaded with no project environment, so it has no \
                 interpreter to run graph generator `{generator}` in"
            ))
        })?;
        let _entered_this_projects_log_route = loaded_project.log_route().enter_on_this_thread();
        crate::core::compiler::compiler_ops::graph_generator_run_in_the_projects_interpreter::run_a_graph_generator_in_the_projects_interpreter(
            project_environment,
            generator,
            fragment_name,
            promoted_settings,
        )
    }

    fn ids_of_the_loaded_projects(&self) -> Vec<String> {
        Runner::ids_of_the_loaded_projects(self)
    }

    fn open_project(&self, request: ProjectOpenOrReloadRequest) -> Result<ProjectActionQueued> {
        Runner::open_project(self, request)
    }

    fn reload_project(&self, request: ProjectOpenOrReloadRequest) -> Result<ProjectActionQueued> {
        Runner::reload_project(self, request)
    }

    fn close_project(&self, project_directory: &Path) -> Result<ProjectActionQueued> {
        Runner::close_project(self, project_directory)
    }

    fn make_the_projects_venv_current(
        &self,
        project_directory: &Path,
    ) -> Result<ProjectActionQueued> {
        Runner::make_the_projects_venv_current(self, project_directory)
    }

    fn create_project(&self, request: CreateProjectRequest) -> Result<ProjectCreationQueued> {
        Runner::create_project(self, request)
    }
    fn list_samples(&self) -> ListSamplesToolResult {
        Runner::list_samples(self)
    }

    fn describe_project_action(&self, action_id: &str) -> Result<ProjectLifecycleAction> {
        Runner::describe_project_action(self, action_id)
    }

    fn cancel_project_action(&self, action_id: &str) -> Result<ProjectLifecycleAction> {
        Runner::cancel_project_action(self, action_id)
    }

    fn project_actions_under_way(&self) -> Vec<ProjectLifecycleAction> {
        Runner::project_actions_under_way(self)
    }

    fn listen_for_each_project_action_change(&self) -> tokio::sync::broadcast::Receiver<String> {
        Runner::listen_for_each_project_action_change(self)
    }

    fn forget_the_comp_of_a_deleted_comp_asset(
        &self,
        project: Uuid,
        comp_asset: Uuid,
    ) -> Result<Option<String>> {
        Runner::forget_the_comp_of_a_deleted_comp_asset(self, project, comp_asset)
    }

    fn remove_project(&self, project_directory: &Path) -> Result<ProjectActionQueued> {
        Runner::remove_project(self, project_directory)
    }

    fn show_the_comp_of_a_comp_asset_under(
        &self,
        project: Uuid,
        comp_asset: Uuid,
        display_name: &str,
    ) -> Option<String> {
        Runner::show_the_comp_of_a_comp_asset_under(self, project, comp_asset, display_name)
    }

    fn load_the_comp_of_a_created_comp_asset(
        &self,
        project_directory: &Path,
        comp_asset: Uuid,
    ) -> Option<ProjectActionQueued> {
        Runner::load_the_comp_of_a_created_comp_asset(self, project_directory, comp_asset)
    }

    fn bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places(
        &self,
        project_directory: &Path,
    ) -> Option<ProjectActionQueued> {
        Runner::bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places(
            self,
            project_directory,
        )
    }

    fn delete_project(&self, project_directory: &Path) -> Result<ProjectActionQueued> {
        Runner::delete_project(self, project_directory)
    }

    fn the_projects_to_read_or_edit(
        &self,
        project_ids: &[String],
    ) -> Result<ProjectsToReadOrEdit<'_>> {
        Runner::the_projects_to_read_or_edit(self, project_ids)
    }

    fn list_open_projects(&self) -> Vec<OpenProjectListing> {
        Runner::list_open_projects(self)
    }

    fn the_project_is_open_once_its_queued_actions_run(&self, project_directory: &Path) -> bool {
        Runner::the_project_named_by_its_directory_is_open_once_its_queued_actions_run(
            self,
            project_directory,
        )
    }

    fn set_project_clock_scale(&self, project_id: &str, scale: f64) -> Result<ProjectClockReading> {
        Runner::set_project_clock_scale(self, project_id, scale)
    }

    fn set_project_time_held(&self, project_id: &str, held: bool) -> Result<()> {
        Runner::set_project_time_held(self, project_id, held)
    }

    fn report_presentation(
        &self,
        project_id: &str,
        presenter: &str,
        presentation: PresentationReported,
    ) -> Result<BeatAsAPresenterFindsIt> {
        Runner::report_presentation(self, project_id, presenter, presentation)
    }

    fn add_a_marker_to_the_recording(
        &self,
        recording_id: &str,
        name: &str,
        author: &ProjectTransactionAuthor,
    ) -> Result<AddRecordingMarkerToolResult> {
        Runner::add_a_marker_to_the_recording(self, recording_id, name, author)
    }

    fn record_an_edit_of_the_project_in(
        &self,
        project_directory: &Path,
        words: &str,
        author: &ProjectTransactionAuthor,
        took_effect_at: Instant,
    ) {
        Runner::record_an_edit_of_the_project_in(
            self,
            project_directory,
            words,
            author,
            took_effect_at,
        );
    }

    fn start_recording(
        &self,
        project_id: &str,
        seconds: Option<u32>,
        graphics_work: GraphicsWorkToCount,
    ) -> Result<StartRecordingToolResult> {
        Runner::start_recording(self, project_id, seconds, graphics_work)
    }

    fn stop_recording(&self, recording_id: &str) -> Result<StopRecordingToolResult> {
        Runner::stop_recording(self, recording_id)
    }

    fn saved_performance_recordings(&self) -> Result<Arc<SavedPerformanceRecordings>> {
        Runner::saved_performance_recordings(self)
    }

    fn lock_the_python_requirements_of_the_project_in(
        &self,
        project_directory: &Path,
    ) -> std::result::Result<(), String> {
        Runner::lock_the_python_requirements_of_the_project_in(self, project_directory)
    }

    fn the_core_nodes_project_directory_this_runtime_carries(&self) -> Option<PathBuf> {
        Runner::the_core_nodes_project_directory_this_runtime_carries(self)
    }

    fn the_core_project_history_directory(&self) -> Option<PathBuf> {
        Runner::the_core_project_history_directory(self)
    }

    fn record_first_party_package_moves_in(
        &self,
        history: Arc<dyn crate::core::runtime::ProjectHistoryRecordingFirstPartyPackageMoves>,
    ) {
        Runner::record_first_party_package_moves_in(self, history)
    }

    fn check_a_projects_extension_code(
        &self,
        project_directory: &Path,
        paths: Option<&[String]>,
    ) -> ExtensionCodeCheck {
        Runner::check_a_projects_extension_code(self, project_directory, paths)
    }

    fn a_template_from_the_extension_sdk_kit(
        &self,
        project_directory: &Path,
        template_file: &str,
    ) -> std::result::Result<ExtensionSdkKitTemplate, String> {
        Runner::a_template_from_the_extension_sdk_kit(self, project_directory, template_file)
    }
}

/// Every capture device `backend` can open, in [`list_audio_capture_devices`]'s order, under the
/// backend's name.
fn audio_capture_devices_on_the_wire(
    backend: &dyn AudioDeviceBackend,
) -> Result<ListAudioCaptureDevicesToolResult> {
    Ok(ListAudioCaptureDevicesToolResult {
        audio_backend: backend.backend_name().to_owned(),
        devices: list_audio_capture_devices(backend)?
            .into_iter()
            .map(audio_capture_device_on_the_wire)
            .collect(),
    })
}

fn audio_capture_device_on_the_wire(device: AudioCaptureDevice) -> AudioCaptureDeviceOnTheWire {
    AudioCaptureDeviceOnTheWire {
        id: device.id,
        name: device.name,
        kind: match device.kind {
            AudioCaptureDeviceKind::Input => AudioCaptureDeviceKindOnTheWire::Input,
            AudioCaptureDeviceKind::OutputMonitor => AudioCaptureDeviceKindOnTheWire::OutputMonitor,
        },
    }
}

/// Every camera `backend` can open, in the order its default picks from, under the backend's
/// name.
fn video_capture_devices_on_the_wire(
    backend: &dyn VideoDeviceBackend,
) -> Result<ListVideoCaptureDevicesToolResult> {
    Ok(ListVideoCaptureDevicesToolResult {
        video_backend: backend.backend_name().to_owned(),
        devices: backend
            .list_capture_devices()?
            .into_iter()
            .map(|VideoCaptureDevice { id, name }| VideoCaptureDeviceOnTheWire { id, name })
            .collect(),
    })
}
