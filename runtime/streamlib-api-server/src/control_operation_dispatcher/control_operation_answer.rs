// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::Serialize;
use serde_json::Value;
use streamlib_control_contract::{
    DiscoverResult, SubscribeFinishedPicturesResult, SubscribeGraphChangesResult,
    SubscribeInputValueChangesResult, SubscribeLivePerformanceResult,
    SubscribeProjectActionChangesResult, SubscribeProjectChangesResult,
    SubscribeProjectLogRecordsResult, SubscribeRecordingChangesResult,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    AddRecordingMarkerToolResult, AssetTransactionToolResult, CancelProjectActionToolResult,
    ChangeRecordingLimitsToolResult, ChangeRecordingToolResult, CloseViewerToolResult,
    CompareRecordingsToolResult, CreateNodeFileToolResult, CreateNodeUiElementToolResult,
    CreateProjectToolResult, DeleteProjectToolResult, DeleteRecordingToolResult,
    DependencyTransactionToolResult, DescribeAssetToolResult, DescribeNodeTypesToolResult,
    DescribeProjectActionToolResult, DescribeRuntimeToolResult, DuplicateProjectToolResult,
    ExportRecordingToolResult, ExternalControlBindingTransactionToolResult,
    FindRecordedBlockToolResult, GraphTransactionToolResult, ImportProjectToolResult,
    ImportRecordingToolResult, LearnExternalControlToolResult, LinkCandidatesCheckResult,
    LinkCheckResult, ListAssetsToolResult, ListAudioCaptureDevicesToolResult,
    ListColorSpacesToolResult, ListCompsToolResult, ListDependenciesToolResult,
    ListExternalControlsToolResult, ListLatePicturesToolResult, ListNodeTypesToolResult,
    ListOpenProjectsToolResult, ListPendingChangesToolResult, ListPinTypesToolResult,
    ListProjectFilesToolResult, ListProjectNodeUiElementsToolResult, ListProjectViewsToolResult,
    ListRecordedLogLinesToolResult, ListRecordedRunsToolResult, ListRecordingsToolResult,
    ListSamplesToolResult, ListVideoCaptureDevicesToolResult, LogsToolResult, OpenViewerToolResult,
    ProjectActionQueuedToolResult, ProjectCodeCheckResult, ProjectFileTransactionToolResult,
    ProjectSettingsTransactionToolResult, ProjectTransactionOnTheWire,
    ProjectTransactionsResourceContents, QueryRecordingToolResult, ReadAssetPreviewToolResult,
    ReadNodeContentsToolResult, ReadPastHourToolResult, ReadProjectFileToolResult,
    ReadProjectTickToolResult, ReadRecordedBlockToolResult, ReadRecordingPicturesToolResult,
    ReadRecordingStretchToolResult, RemoveProjectToolResult, ReportExternalControlMoveToolResult,
    ReportPresentationToolResult, SetNodeTypeGroupToolResult, SetOscListeningToolResult,
    SetProjectClockScaleToolResult, SetProjectTimeHeldToolResult, SetRemoteEventsToolResult,
    StartRecordingToolResult, StopRecordingToolResult, TotalRecordedBlocksToolResult,
    TotalRecordedMeshesToolResult, TotalRecordedRunsByNodeToolResult,
    TotalRecordedShaderNumbersToolResult, UpdateDependencyToolResult,
};

/// What a registered operation answers when it is not refused; it serializes as the result it
/// holds.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum ControlOperationAnswer {
    /// `discover`'s.
    Discover(DiscoverResult),
    /// `subscribe_project_changes`'.
    SubscribeProjectChanges(SubscribeProjectChangesResult),
    /// `subscribe_project_log_records`'.
    SubscribeProjectLogRecords(SubscribeProjectLogRecordsResult),
    /// `subscribe_graph_changes`'.
    SubscribeGraphChanges(SubscribeGraphChangesResult),
    /// `subscribe_input_value_changes`'.
    SubscribeInputValueChanges(SubscribeInputValueChangesResult),
    /// `subscribe_live_performance`'s.
    SubscribeLivePerformance(SubscribeLivePerformanceResult),
    /// `subscribe_finished_pictures`'.
    SubscribeFinishedPictures(SubscribeFinishedPicturesResult),
    /// `read_project_tick`'s.
    ReadProjectTick(ReadProjectTickToolResult),
    /// `read_node_contents`'.
    ReadNodeContents(ReadNodeContentsToolResult),
    /// `read_past_hour`'s.
    ReadPastHour(ReadPastHourToolResult),
    /// `subscribe_project_action_changes`'.
    SubscribeProjectActionChanges(SubscribeProjectActionChangesResult),
    /// `describe_runtime`'s.
    DescribeRuntime(DescribeRuntimeToolResult),
    /// `list_audio_capture_devices`'.
    ListAudioCaptureDevices(ListAudioCaptureDevicesToolResult),
    /// `list_video_capture_devices`'.
    ListVideoCaptureDevices(ListVideoCaptureDevicesToolResult),
    /// `start_recording`'s.
    StartRecording(StartRecordingToolResult),
    /// `stop_recording`'s.
    StopRecording(StopRecordingToolResult),
    /// `add_recording_marker`'s.
    AddRecordingMarker(AddRecordingMarkerToolResult),
    /// `list_recordings`'.
    ListRecordings(ListRecordingsToolResult),
    /// `change_recording`'s.
    ChangeRecording(ChangeRecordingToolResult),
    /// `export_recording`'s.
    ExportRecording(ExportRecordingToolResult),
    /// `import_recording`'s.
    ImportRecording(Box<ImportRecordingToolResult>),
    /// `delete_recording`'s.
    DeleteRecording(DeleteRecordingToolResult),
    /// `list_recorded_runs`'.
    ListRecordedRuns(ListRecordedRunsToolResult),
    /// `total_recorded_runs_by_node`'s.
    TotalRecordedRunsByNode(TotalRecordedRunsByNodeToolResult),
    /// `total_recorded_blocks`'s.
    TotalRecordedBlocks(TotalRecordedBlocksToolResult),
    /// `total_recorded_meshes`'.
    TotalRecordedMeshes(TotalRecordedMeshesToolResult),
    /// `total_recorded_shader_numbers`'.
    TotalRecordedShaderNumbers(TotalRecordedShaderNumbersToolResult),
    /// `compare_recordings`'.
    CompareRecordings(Box<CompareRecordingsToolResult>),
    /// `find_recorded_block`'s.
    FindRecordedBlock(FindRecordedBlockToolResult),
    /// `list_recorded_log_lines`'s.
    ListRecordedLogLines(ListRecordedLogLinesToolResult),
    /// `query_recording`'s.
    QueryRecording(QueryRecordingToolResult),
    /// `read_recording_stretch`'s.
    ReadRecordingStretch(ReadRecordingStretchToolResult),
    /// `read_recording_pictures`'.
    ReadRecordingPictures(ReadRecordingPicturesToolResult),
    /// `list_late_pictures`'.
    ListLatePictures(ListLatePicturesToolResult),
    /// `read_recorded_block`'s.
    ReadRecordedBlock(ReadRecordedBlockToolResult),
    /// `change_recording_limits`'.
    ChangeRecordingLimits(ChangeRecordingLimitsToolResult),
    /// `subscribe_recording_changes`'.
    SubscribeRecordingChanges(SubscribeRecordingChangesResult),
    /// `list_external_controls`'s.
    ListExternalControls(ListExternalControlsToolResult),
    /// `learn_external_control`'s.
    LearnExternalControl(LearnExternalControlToolResult),
    /// A change of an external control binding's.
    ExternalControlBindingTransaction(ExternalControlBindingTransactionToolResult),
    /// `set_osc_listening`'s.
    SetOscListening(SetOscListeningToolResult),
    /// `set_remote_events`'.
    SetRemoteEvents(SetRemoteEventsToolResult),
    /// `report_external_control_move`'s.
    ReportExternalControlMove(ReportExternalControlMoveToolResult),
    /// `list_open_projects`'s.
    ListOpenProjects(ListOpenProjectsToolResult),
    /// `graph`'s: one comp's graph, or every loaded comp's.
    Graph(Value),
    /// A graph edit's: the transaction it applied.
    GraphTransaction(GraphTransactionToolResult),
    /// `check_link`'s: what `connect` would answer.
    CheckLink(LinkCheckResult),
    /// `check_link_candidates`': what `check_link` would answer for each candidate.
    CheckLinkCandidates(LinkCandidatesCheckResult),
    /// A queued project project action's: its id and its project.
    ProjectProjectActionQueued(ProjectActionQueuedToolResult),
    /// `remove_project`'s.
    RemoveProject(RemoveProjectToolResult),
    /// `describe_project_action`'s.
    DescribeProjectAction(DescribeProjectActionToolResult),
    /// `cancel_project_action`'s.
    CancelProjectAction(CancelProjectActionToolResult),
    /// A project settings change's: the transaction it applied and how people see the project.
    ProjectSettingsTransaction(ProjectSettingsTransactionToolResult),
    /// `list_pending_changes`'s.
    ListPendingChanges(ListPendingChangesToolResult),
    /// `duplicate_project`'s, and `duplicate_project_before_change`'s.
    DuplicateProject(DuplicateProjectToolResult),
    /// `delete_project`'s.
    DeleteProject(DeleteProjectToolResult),
    /// `list_assets`'s.
    ListAssets(ListAssetsToolResult),
    /// `list_comps`'.
    ListComps(ListCompsToolResult),
    /// `read_project_changes`'.
    ReadProjectChanges(ProjectTransactionsResourceContents),
    /// `describe_asset`'s.
    DescribeAsset(DescribeAssetToolResult),
    /// `read_asset_preview`'s.
    ReadAssetPreview(ReadAssetPreviewToolResult),
    /// `import_asset`'s.
    AssetTransaction(AssetTransactionToolResult),
    /// `add_dependency`'s.
    DependencyTransaction(DependencyTransactionToolResult),
    /// `update_dependency`'s.
    UpdateDependency(UpdateDependencyToolResult),
    /// `list_dependencies`'s.
    ListDependencies(ListDependenciesToolResult),
    /// `list_project_files`'s.
    ListProjectFiles(ListProjectFilesToolResult),
    /// `read_project_file`'s.
    ReadProjectFile(ReadProjectFileToolResult),
    /// `create_node_file`'s.
    CreateNodeFile(CreateNodeFileToolResult),
    /// `create_node_ui_element`'s.
    CreateNodeUiElement(CreateNodeUiElementToolResult),
    /// `write_project_file`'s.
    ProjectFileTransaction(ProjectFileTransactionToolResult),
    /// `check_project_code`'s.
    CheckProjectCode(ProjectCodeCheckResult),
    /// `list_pin_types`'.
    ListPinTypes(ListPinTypesToolResult),
    /// `list_node_types`'.
    ListNodeTypes(ListNodeTypesToolResult),
    /// `describe_node_types`'.
    DescribeNodeTypes(DescribeNodeTypesToolResult),
    /// `set_node_type_group`'s.
    SetNodeTypeGroup(SetNodeTypeGroupToolResult),
    /// `list_project_views`'s.
    ListProjectViews(ListProjectViewsToolResult),
    /// `list_project_node_ui_elements`'.
    ListProjectNodeUiElements(ListProjectNodeUiElementsToolResult),
    /// `import_project`'s.
    ImportProject(ImportProjectToolResult),
    /// `logs`'s.
    Logs(LogsToolResult),
    /// `open_viewer`'s.
    OpenViewer(OpenViewerToolResult),
    /// `close_viewer`'s.
    CloseViewer(CloseViewerToolResult),
    /// `set_project_clock_scale`'s.
    SetProjectClockScale(SetProjectClockScaleToolResult),
    /// `set_project_time_held`'s.
    SetProjectTimeHeld(SetProjectTimeHeldToolResult),
    /// `report_presentation`'s.
    ReportPresentation(ReportPresentationToolResult),
    /// `list_color_spaces`'s.
    ListColorSpaces(ListColorSpacesToolResult),
    /// `create_project`'s.
    CreateProject(CreateProjectToolResult),
    /// `list_samples`'s.
    ListSamples(ListSamplesToolResult),
    /// `undo`'s.
    ProjectTransaction(ProjectTransactionOnTheWire),
}
