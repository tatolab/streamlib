// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::{Path, PathBuf};
use std::sync::Arc;

use uuid::Uuid;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    AudioCaptureDeviceKindOnTheWire, AudioCaptureDeviceOnTheWire, DescribeRuntimeToolResult,
    ListAudioCaptureDevicesToolResult, ListSamplesToolResult, ListVideoCaptureDevicesToolResult,
    VideoCaptureDeviceOnTheWire,
};

use crate::core::NodeDescriptor;
use crate::core::compiler::compiler_ops::extension_code_checked_against_the_kit::{
    ExtensionCodeCheck, ExtensionSdkKitTemplate,
};
use crate::core::context::{
    AudioCaptureDevice, AudioCaptureDeviceKind, AudioDeviceBackend, StreamClockReading,
    VideoCaptureDevice, VideoDeviceBackend, list_audio_capture_devices, probe_audio_device_backend,
    probe_video_device_backend,
};
use crate::core::descriptors::PinConversion;
use crate::core::error::Result;
use crate::core::nodes::InstalledModuleOfANodeType;
use crate::core::pubsub::LoadedStreamIdentity;
use crate::core::runtime::operations::RuntimeOperations;
use crate::core::runtime::{
    CreateProjectRequest, MachineName, ProjectCreationQueued, ProjectOpenOrReloadRequest,
    ProjectPausedOrResumed, Runner, StreamAction, StreamActionQueued, StreamListing,
    StreamsToReadOrEdit,
};

/// What the local API reaches a runtime through: the runtime's description, the
/// stream a call names, a stream's node catalog, and the stream
/// actions.
///
/// `open_project`, `reload_project`, `close_project`, `remove_project` and the
/// `start_playback` and `stop_playback` calls answer at once, their actions running on the project's stream action queue; every
/// other call may block on the stream table, so the local API calls each from a
/// blocking task.
///
/// Implemented by [`Runner`], and by the control plane's test stubs.
pub trait OperationsOnTheStreamsLoadedInThisRuntime: Send + Sync {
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

    /// The operations on the loaded stream `stream_id` names. Refused with
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) naming the loaded streams when it is not loaded.
    fn runtime_operations_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<Arc<dyn RuntimeOperations>>;

    /// The identity, and so the event topic, of the stream `stream_id` names as it is loaded now,
    /// with the same [`Error::NotFound`](crate::core::error::Error::NotFound) refusal; a stream
    /// loaded again answers a new one.
    fn loaded_stream_identity_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<LoadedStreamIdentity>;

    /// The node types the stream `stream_id` names resolves: a loaded stream's
    /// native ones, the views its project brings and the ones described in its
    /// own interpreter; a stream this runtime lists and has not loaded, held
    /// from its graph document alone, the native ones and the views its project
    /// brings, as none of its node code is read. Refused with
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) naming the
    /// loaded and the recorded streams for a stream this runtime does not hold.
    fn node_catalog_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<Vec<NodeDescriptor>>;

    /// The node types described in the own interpreter of the loaded stream
    /// `stream_id` names that no installed module declares, with the same
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) refusal.
    fn node_types_described_in_the_interpreter_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<Vec<NodeDescriptor>>;

    /// The node types installed modules declare in the `tatolab.nodes`
    /// entry points of the loaded stream `stream_id` names, each with the
    /// distribution declaring it, with the same
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) refusal.
    fn node_types_installed_modules_declare_in_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<Vec<(NodeDescriptor, InstalledModuleOfANodeType)>>;

    /// The conversion each node type the loaded stream `stream_id` names resolves states, as
    /// its link verdict reads them, with the same
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) refusal.
    fn pin_conversions_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<Arc<[PinConversion]>>;

    /// Run the project's graph generator `generator` over `promoted_settings` as a fragment
    /// named `fragment_name`, or its own name, in the own interpreter of the loaded stream
    /// `stream_id` names, answering the fragment node it is stored as, its nodes and links by
    /// name; refused with the project's own traceback, and as
    /// [`Error::NotFound`](crate::core::error::Error::NotFound) for a stream not loaded.
    fn run_a_graph_generator_in_the_interpreter_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
        generator: &str,
        fragment_name: Option<&str>,
        promoted_settings: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Value>;

    /// The ids of the loaded streams, in order.
    fn ids_of_the_loaded_streams(&self) -> Vec<String>;

    /// [`Runner::open_project`].
    fn open_project(&self, request: ProjectOpenOrReloadRequest) -> Result<StreamActionQueued>;

    /// [`Runner::reload_project`].
    fn reload_project(&self, request: ProjectOpenOrReloadRequest) -> Result<StreamActionQueued>;

    /// [`Runner::close_project`].
    fn close_project(&self, project_directory: &Path) -> Result<StreamActionQueued>;

    /// [`Runner::start_playback`].
    fn start_playback(&self, project_directory: &Path) -> Result<StreamActionQueued>;

    /// [`Runner::make_the_projects_venv_current`].
    fn make_the_projects_venv_current(
        &self,
        project_directory: &Path,
    ) -> Result<StreamActionQueued>;

    /// [`Runner::create_project`].
    fn create_project(&self, request: CreateProjectRequest) -> Result<ProjectCreationQueued>;

    /// [`Runner::list_samples`].
    fn list_samples(&self) -> ListSamplesToolResult;

    /// [`Runner::describe_stream_action`].
    fn describe_stream_action(&self, action_id: &str) -> Result<StreamAction>;

    /// [`Runner::cancel_stream_action`].
    fn cancel_stream_action(&self, action_id: &str) -> Result<StreamAction>;

    /// [`Runner::stream_actions_under_way`].
    fn stream_actions_under_way(&self) -> Vec<StreamAction>;

    /// [`Runner::listen_for_each_stream_action_change`].
    fn listen_for_each_stream_action_change(&self) -> tokio::sync::broadcast::Receiver<String>;

    /// [`Runner::forget_the_stream_of_a_deleted_stream_asset`].
    fn forget_the_stream_of_a_deleted_stream_asset(
        &self,
        project: Uuid,
        stream_asset: Uuid,
    ) -> Result<Option<String>>;

    /// [`Runner::stop_playback`].
    fn stop_playback(&self, project_directory: &Path) -> Result<StreamActionQueued>;

    /// [`Runner::remove_project`].
    fn remove_project(&self, project_directory: &Path) -> Result<StreamActionQueued>;

    /// [`Runner::delete_project`].
    fn delete_project(&self, project_directory: &Path) -> Result<StreamActionQueued>;

    /// [`Runner::pause_playback`].
    fn pause_playback(&self, project_directory: &Path) -> Result<ProjectPausedOrResumed>;

    /// [`Runner::resume_playback`].
    fn resume_playback(&self, project_directory: &Path) -> Result<ProjectPausedOrResumed>;

    /// [`Runner::show_the_stream_of_a_stream_asset_under`].
    fn show_the_stream_of_a_stream_asset_under(
        &self,
        project: Uuid,
        stream_asset: Uuid,
        display_name: &str,
    ) -> Option<String>;

    /// [`Runner::load_the_stream_of_a_created_stream_asset`].
    fn load_the_stream_of_a_created_stream_asset(
        &self,
        project_directory: &Path,
        stream_asset: Uuid,
    ) -> Option<StreamActionQueued>;

    /// [`Runner::bring_the_streams_the_project_runs_as_its_own_in_line_with_what_it_places`].
    fn bring_the_streams_the_project_runs_as_its_own_in_line_with_what_it_places(
        &self,
        project_directory: &Path,
    ) -> Option<StreamActionQueued>;

    /// [`Runner::list_streams`].
    fn list_streams(&self) -> Vec<StreamListing>;

    /// Whether the project in `project_directory` is open once the actions queued on it have
    /// run, which is when `reload_project` is queued for it and `open_project` refused.
    fn the_project_is_open_once_its_queued_actions_run(&self, project_directory: &Path) -> bool;

    /// [`Runner::the_streams_to_read_or_edit`].
    fn the_streams_to_read_or_edit(&self, stream_ids: &[String])
    -> Result<StreamsToReadOrEdit<'_>>;

    /// [`Runner::set_stream_clock_scale`].
    fn set_stream_clock_scale(&self, stream_id: &str, scale: f64) -> Result<StreamClockReading>;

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

impl OperationsOnTheStreamsLoadedInThisRuntime for Runner {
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

    fn runtime_operations_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<Arc<dyn RuntimeOperations>> {
        self.loaded_stream_of_the_id(stream_id)
            .map(|stream| stream as Arc<dyn RuntimeOperations>)
    }

    fn loaded_stream_identity_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<LoadedStreamIdentity> {
        self.loaded_stream_of_the_id(stream_id)
            .map(|stream| stream.loaded_stream_identity().clone())
    }

    fn node_catalog_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<Vec<NodeDescriptor>> {
        self.the_streams_to_read_or_edit(&[stream_id.to_owned()])?
            .node_catalog_of(stream_id)
    }

    fn node_types_described_in_the_interpreter_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<Vec<NodeDescriptor>> {
        self.loaded_stream_of_the_id(stream_id).map(|stream| {
            stream
                .node_types_this_stream_resolves()
                .descriptors_described_in_this_streams_node_interpreter_no_installed_module_declares()
        })
    }

    fn node_types_installed_modules_declare_in_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<Vec<(NodeDescriptor, InstalledModuleOfANodeType)>> {
        self.loaded_stream_of_the_id(stream_id).map(|stream| {
            stream
                .node_types_this_stream_resolves()
                .node_types_installed_modules_declare()
        })
    }

    fn pin_conversions_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
    ) -> Result<Arc<[PinConversion]>> {
        self.loaded_stream_of_the_id(stream_id)
            .map(|stream| stream.node_types_this_stream_resolves().pin_conversions())
    }

    fn run_a_graph_generator_in_the_interpreter_of_the_stream_a_call_names(
        &self,
        stream_id: &str,
        generator: &str,
        fragment_name: Option<&str>,
        promoted_settings: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Value> {
        let stream = self.loaded_stream_of_the_id(stream_id)?;
        let stream_environment = stream.stream_environment().ok_or_else(|| {
            crate::core::error::Error::Configuration(format!(
                "stream `{stream_id}` was loaded with no stream environment, so it has no \
                 interpreter to run graph generator `{generator}` in"
            ))
        })?;
        let _entered_this_streams_log_route = stream.log_route().enter_on_this_thread();
        crate::core::compiler::compiler_ops::graph_generator_run_in_the_projects_interpreter::run_a_graph_generator_in_the_projects_interpreter(
            stream_environment,
            generator,
            fragment_name,
            promoted_settings,
        )
    }

    fn ids_of_the_loaded_streams(&self) -> Vec<String> {
        Runner::ids_of_the_loaded_streams(self)
    }

    fn open_project(&self, request: ProjectOpenOrReloadRequest) -> Result<StreamActionQueued> {
        Runner::open_project(self, request)
    }

    fn reload_project(&self, request: ProjectOpenOrReloadRequest) -> Result<StreamActionQueued> {
        Runner::reload_project(self, request)
    }

    fn close_project(&self, project_directory: &Path) -> Result<StreamActionQueued> {
        Runner::close_project(self, project_directory)
    }

    fn start_playback(&self, project_directory: &Path) -> Result<StreamActionQueued> {
        Runner::start_playback(self, project_directory)
    }

    fn make_the_projects_venv_current(
        &self,
        project_directory: &Path,
    ) -> Result<StreamActionQueued> {
        Runner::make_the_projects_venv_current(self, project_directory)
    }

    fn create_project(&self, request: CreateProjectRequest) -> Result<ProjectCreationQueued> {
        Runner::create_project(self, request)
    }
    fn list_samples(&self) -> ListSamplesToolResult {
        Runner::list_samples(self)
    }

    fn describe_stream_action(&self, action_id: &str) -> Result<StreamAction> {
        Runner::describe_stream_action(self, action_id)
    }

    fn cancel_stream_action(&self, action_id: &str) -> Result<StreamAction> {
        Runner::cancel_stream_action(self, action_id)
    }

    fn stream_actions_under_way(&self) -> Vec<StreamAction> {
        Runner::stream_actions_under_way(self)
    }

    fn listen_for_each_stream_action_change(&self) -> tokio::sync::broadcast::Receiver<String> {
        Runner::listen_for_each_stream_action_change(self)
    }

    fn forget_the_stream_of_a_deleted_stream_asset(
        &self,
        project: Uuid,
        stream_asset: Uuid,
    ) -> Result<Option<String>> {
        Runner::forget_the_stream_of_a_deleted_stream_asset(self, project, stream_asset)
    }

    fn stop_playback(&self, project_directory: &Path) -> Result<StreamActionQueued> {
        Runner::stop_playback(self, project_directory)
    }

    fn pause_playback(&self, project_directory: &Path) -> Result<ProjectPausedOrResumed> {
        Runner::pause_playback(self, project_directory)
    }

    fn resume_playback(&self, project_directory: &Path) -> Result<ProjectPausedOrResumed> {
        Runner::resume_playback(self, project_directory)
    }

    fn remove_project(&self, project_directory: &Path) -> Result<StreamActionQueued> {
        Runner::remove_project(self, project_directory)
    }

    fn show_the_stream_of_a_stream_asset_under(
        &self,
        project: Uuid,
        stream_asset: Uuid,
        display_name: &str,
    ) -> Option<String> {
        Runner::show_the_stream_of_a_stream_asset_under(self, project, stream_asset, display_name)
    }

    fn load_the_stream_of_a_created_stream_asset(
        &self,
        project_directory: &Path,
        stream_asset: Uuid,
    ) -> Option<StreamActionQueued> {
        Runner::load_the_stream_of_a_created_stream_asset(self, project_directory, stream_asset)
    }

    fn bring_the_streams_the_project_runs_as_its_own_in_line_with_what_it_places(
        &self,
        project_directory: &Path,
    ) -> Option<StreamActionQueued> {
        Runner::bring_the_streams_the_project_runs_as_its_own_in_line_with_what_it_places(
            self,
            project_directory,
        )
    }

    fn delete_project(&self, project_directory: &Path) -> Result<StreamActionQueued> {
        Runner::delete_project(self, project_directory)
    }

    fn the_streams_to_read_or_edit(
        &self,
        stream_ids: &[String],
    ) -> Result<StreamsToReadOrEdit<'_>> {
        Runner::the_streams_to_read_or_edit(self, stream_ids)
    }

    fn list_streams(&self) -> Vec<StreamListing> {
        Runner::list_streams(self)
    }

    fn the_project_is_open_once_its_queued_actions_run(&self, project_directory: &Path) -> bool {
        Runner::the_project_named_by_its_directory_is_open_once_its_queued_actions_run(
            self,
            project_directory,
        )
    }

    fn set_stream_clock_scale(&self, stream_id: &str, scale: f64) -> Result<StreamClockReading> {
        Runner::set_stream_clock_scale(self, stream_id, scale)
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
