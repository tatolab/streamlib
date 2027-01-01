// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Every operation the registry holds, the table the adapters iterate, and the one call type a
//! dispatcher matches on.

use serde_json::Value;

use crate::control_operation::{
    ControlOperation, ControlOperationDeclaration, ControlOperationExposure,
};
use crate::control_operation_refusals::{ParamsThatDoNotMatchTheirSchema, the_params_read_as};
use crate::control_operation_requests::{
    AcceptOrUndoChangeRequest, AddDependencyRequest, AddGroupRequest, AddNodeRequest,
    AddNoteRequest, AddRecordingMarkerRequest, ChangeRecordingLimitsRequest,
    ChangeRecordingRequest, CheckLinkCandidatesRequest, CheckLinkRequest, CheckProjectCodeRequest,
    CloseViewerRequest, CollapseSelectionIntoSubgraphRequest, CompareRecordingsRequest,
    CreateCompRequest, CreateNodeFileRequest, CreateNodeUiElementRequest, CreateProjectRequest,
    DeleteAssetRequest, DeleteCompRequest, DeleteRecordingRequest, DescribeAssetRequest,
    DescribeNodeTypesRequest, DescribeRuntimeRequest, DiscoverRequest,
    DuplicateProjectBeforeChangeRequest, DuplicateProjectRequest, ExportRecordingRequest,
    FindRecordedBlockRequest, GraphRequest, ImportAssetRequest, ImportGraphGeneratorRequest,
    ImportProjectRequest, LearnExternalControlRequest, ListAssetsRequest,
    ListAudioCaptureDevicesRequest, ListCompsRequest, ListDependenciesRequest,
    ListExternalControlsRequest, ListLatePicturesRequest, ListNodeTypesRequest,
    ListOpenProjectsRequest, ListPinTypesRequest, ListProjectFilesRequest,
    ListProjectNodeUiElementsRequest, ListProjectViewsRequest, ListRecordedLogLinesRequest,
    ListRecordedRunsRequest, ListRecordingsRequest, ListSamplesRequest,
    ListVideoCaptureDevicesRequest, LogsRequest, OneLinkGraphEditRequest, OneNodeGraphEditRequest,
    OneProjectActionRequest, OneProjectByItsDirectoryRequest, OpenOrReloadProjectRequest,
    OpenViewerRequest, PutBackChangeValuesRequest, QueryRecordingRequest, ReadAssetPreviewRequest,
    ReadPastHourRequest, ReadProjectChangesRequest, ReadProjectFileRequest, ReadProjectTickRequest,
    ReadRecordedBlockRequest, ReadRecordingPicturesRequest, ReadRecordingStretchRequest,
    RefreshFragmentsRequest, RelocateAssetRequest, RemoveDependencyRequest,
    RemoveExternalControlBindingRequest, RemoveGroupRequest, RemoveNoteRequest, RenameNodeRequest,
    RenameProjectRequest, ReplaceAssetRequest, ReportExternalControlMoveRequest,
    ReportPresentationRequest, SetAssetSettingsRequest, SetCompDisplayNameRequest,
    SetExternalControlBindingRequest, SetGroupFieldsRequest, SetNodeInputValueRequest,
    SetNodeTypeGroupRequest, SetNoteFieldsRequest, SetOscListeningRequest,
    SetProjectClockScaleRequest, SetProjectCoverRequest, SetProjectDescriptionRequest,
    SetProjectOcioRequest, SetProjectTimeHeldRequest, SetRemoteEventsRequest,
    SetStudioFieldsRequest, StartRecordingRequest, StopRecordingRequest,
    SubscribeFinishedPicturesRequest, SubscribeGraphChangesRequest,
    SubscribeInputValueChangesRequest, SubscribeLivePerformanceRequest,
    SubscribeProjectActionChangesRequest, SubscribeProjectChangesRequest,
    SubscribeProjectLogRecordsRequest, SubscribeRecordingChangesRequest,
    TotalRecordedBlocksRequest, TotalRecordedMeshesRequest, TotalRecordedRunsByNodeRequest,
    TransactRequest, UndoOrRedoRequest, UnlockSubgraphRequest, UpdateDependencyRequest,
    UseDependencyCompRequest, WriteProjectFileRequest,
};

mod assets_and_comps;
mod dependencies;
mod discovery_and_subscriptions;
mod external_controls;
mod graph_edits;
mod node_types;
mod pending_changes;
mod performance_recordings;
mod project_actions;
mod project_files_and_views;
mod project_lifecycle;
mod worked_examples;

pub use assets_and_comps::{
    CreateComp, DeleteAsset, DeleteComp, DescribeAsset, ImportAsset, ListAssets, ListComps,
    ReadAssetPreview, RelocateAsset, ReplaceAsset, SetAssetSettings, SetCompDisplayName,
};
pub use dependencies::{
    AddDependency, ListDependencies, RefreshFragments, RemoveDependency, UpdateDependency,
    UseDependencyComp,
};
pub use discovery_and_subscriptions::{
    DescribeRuntime, Discover, Graph, ListAudioCaptureDevices, ListOpenProjects,
    ListVideoCaptureDevices, Logs, ReadPastHour, ReadProjectChanges, ReadProjectTick,
    SubscribeFinishedPictures, SubscribeGraphChanges, SubscribeInputValueChanges,
    SubscribeLivePerformance, SubscribeProjectActionChanges, SubscribeProjectChanges,
    SubscribeProjectLogRecords,
};
pub use external_controls::{
    LearnExternalControl, ListExternalControls, RemoveExternalControlBinding,
    ReportExternalControlMove, SetExternalControlBinding, SetOscListening, SetRemoteEvents,
};
pub use graph_edits::{
    AddGroup, AddNode, AddNote, CheckLink, CheckLinkCandidates, CollapseSelectionIntoSubgraph,
    Connect, Disconnect, ImportGraphGenerator, Redo, RemoveGroup, RemoveNode, RemoveNote,
    RenameNode, SetGroupFields, SetNodeInputValue, SetNoteFields, SetStudioFields, Transact, Undo,
    UnlockSubgraph,
};
pub use node_types::{DescribeNodeTypes, ListNodeTypes, ListPinTypes, SetNodeTypeGroup};
pub use pending_changes::{
    AcceptChange, DuplicateProjectBeforeChange, ListPendingChanges, PutBackChangeValues, UndoChange,
};
pub use performance_recordings::{
    AddRecordingMarker, ChangeRecording, ChangeRecordingLimits, CompareRecordings, DeleteRecording,
    ExportRecording, FindRecordedBlock, ListLatePictures, ListRecordedLogLines, ListRecordedRuns,
    ListRecordings, QueryRecording, ReadRecordedBlock, ReadRecordingPictures, ReadRecordingStretch,
    StartRecording, StopRecording, SubscribeRecordingChanges, TotalRecordedBlocks,
    TotalRecordedMeshes, TotalRecordedRunsByNode,
};
pub use project_actions::{
    CancelProjectAction, DescribeProjectAction, ReportPresentation, SetProjectClockScale,
    SetProjectTimeHeld,
};
pub use project_files_and_views::{
    CheckProjectCode, CloseViewer, CreateNodeFile, CreateNodeUiElement, ListProjectFiles,
    ListProjectNodeUiElements, ListProjectViews, OpenViewer, ReadProjectFile, WriteProjectFile,
};
pub use project_lifecycle::{
    CloseProject, CreateProject, DeleteProject, DuplicateProject, ImportProject, ListColorSpaces,
    ListSamples, OpenProject, ReloadProject, RemoveProject, RenameProject, SetProjectCover,
    SetProjectDescription, SetProjectOcio,
};

/// The contract's version: bumped only by a breaking change to an operation a release served.
pub const CONTROL_CONTRACT_VERSION: u32 = 7;

/// The contract's revision: raised by an addition, or by a break of a version no release has
/// served yet, and reset to 0 when the version is bumped.
pub const CONTROL_CONTRACT_REVISION: u32 = 56;

const EVERY_SURFACE: &[ControlOperationExposure] = &[
    ControlOperationExposure::Studio,
    ControlOperationExposure::Agent,
    ControlOperationExposure::Public,
];

const EVERY_SURFACE_BUT_THE_AGENT_SURFACE: &[ControlOperationExposure] = &[
    ControlOperationExposure::Studio,
    ControlOperationExposure::Public,
];

/// Every operation the registry holds, in the order the contract file lists them.
pub const CONTROL_OPERATIONS: &[ControlOperationDeclaration] = &[
    ControlOperationDeclaration::of::<Discover>(),
    ControlOperationDeclaration::of::<SubscribeProjectChanges>(),
    ControlOperationDeclaration::of::<SubscribeGraphChanges>(),
    ControlOperationDeclaration::of::<SubscribeInputValueChanges>(),
    ControlOperationDeclaration::of::<SubscribeLivePerformance>(),
    ControlOperationDeclaration::of::<SubscribeFinishedPictures>(),
    ControlOperationDeclaration::of::<ReadProjectTick>(),
    ControlOperationDeclaration::of::<ReadPastHour>(),
    ControlOperationDeclaration::of::<SubscribeProjectActionChanges>(),
    ControlOperationDeclaration::of::<SubscribeProjectLogRecords>(),
    ControlOperationDeclaration::of::<DescribeRuntime>(),
    ControlOperationDeclaration::of::<ListAudioCaptureDevices>(),
    ControlOperationDeclaration::of::<ListVideoCaptureDevices>(),
    ControlOperationDeclaration::of::<StartRecording>(),
    ControlOperationDeclaration::of::<AddRecordingMarker>(),
    ControlOperationDeclaration::of::<StopRecording>(),
    ControlOperationDeclaration::of::<ListRecordings>(),
    ControlOperationDeclaration::of::<ChangeRecording>(),
    ControlOperationDeclaration::of::<ExportRecording>(),
    ControlOperationDeclaration::of::<DeleteRecording>(),
    ControlOperationDeclaration::of::<ListRecordedRuns>(),
    ControlOperationDeclaration::of::<TotalRecordedRunsByNode>(),
    ControlOperationDeclaration::of::<TotalRecordedBlocks>(),
    ControlOperationDeclaration::of::<TotalRecordedMeshes>(),
    ControlOperationDeclaration::of::<CompareRecordings>(),
    ControlOperationDeclaration::of::<FindRecordedBlock>(),
    ControlOperationDeclaration::of::<ListRecordedLogLines>(),
    ControlOperationDeclaration::of::<QueryRecording>(),
    ControlOperationDeclaration::of::<ReadRecordingStretch>(),
    ControlOperationDeclaration::of::<ReadRecordingPictures>(),
    ControlOperationDeclaration::of::<ListLatePictures>(),
    ControlOperationDeclaration::of::<ReadRecordedBlock>(),
    ControlOperationDeclaration::of::<ChangeRecordingLimits>(),
    ControlOperationDeclaration::of::<SubscribeRecordingChanges>(),
    ControlOperationDeclaration::of::<ListExternalControls>(),
    ControlOperationDeclaration::of::<LearnExternalControl>(),
    ControlOperationDeclaration::of::<SetExternalControlBinding>(),
    ControlOperationDeclaration::of::<RemoveExternalControlBinding>(),
    ControlOperationDeclaration::of::<SetOscListening>(),
    ControlOperationDeclaration::of::<ReportExternalControlMove>(),
    ControlOperationDeclaration::of::<SetRemoteEvents>(),
    ControlOperationDeclaration::of::<ListOpenProjects>(),
    ControlOperationDeclaration::of::<Graph>(),
    ControlOperationDeclaration::of::<Transact>(),
    ControlOperationDeclaration::of::<AddNode>(),
    ControlOperationDeclaration::of::<Connect>(),
    ControlOperationDeclaration::of::<CheckLink>(),
    ControlOperationDeclaration::of::<CheckLinkCandidates>(),
    ControlOperationDeclaration::of::<ImportGraphGenerator>(),
    ControlOperationDeclaration::of::<RemoveNode>(),
    ControlOperationDeclaration::of::<Disconnect>(),
    ControlOperationDeclaration::of::<SetNodeInputValue>(),
    ControlOperationDeclaration::of::<RenameNode>(),
    ControlOperationDeclaration::of::<SetStudioFields>(),
    ControlOperationDeclaration::of::<AddGroup>(),
    ControlOperationDeclaration::of::<SetGroupFields>(),
    ControlOperationDeclaration::of::<CollapseSelectionIntoSubgraph>(),
    ControlOperationDeclaration::of::<UnlockSubgraph>(),
    ControlOperationDeclaration::of::<AddNote>(),
    ControlOperationDeclaration::of::<SetNoteFields>(),
    ControlOperationDeclaration::of::<RemoveNote>(),
    ControlOperationDeclaration::of::<RemoveGroup>(),
    ControlOperationDeclaration::of::<OpenProject>(),
    ControlOperationDeclaration::of::<ReloadProject>(),
    ControlOperationDeclaration::of::<CloseProject>(),
    ControlOperationDeclaration::of::<RemoveProject>(),
    ControlOperationDeclaration::of::<DescribeProjectAction>(),
    ControlOperationDeclaration::of::<CancelProjectAction>(),
    ControlOperationDeclaration::of::<RenameProject>(),
    ControlOperationDeclaration::of::<SetProjectDescription>(),
    ControlOperationDeclaration::of::<SetProjectCover>(),
    ControlOperationDeclaration::of::<SetProjectOcio>(),
    ControlOperationDeclaration::of::<ListColorSpaces>(),
    ControlOperationDeclaration::of::<DuplicateProject>(),
    ControlOperationDeclaration::of::<DeleteProject>(),
    ControlOperationDeclaration::of::<ListAssets>(),
    ControlOperationDeclaration::of::<ListComps>(),
    ControlOperationDeclaration::of::<ReadProjectChanges>(),
    ControlOperationDeclaration::of::<DescribeAsset>(),
    ControlOperationDeclaration::of::<ReadAssetPreview>(),
    ControlOperationDeclaration::of::<ImportAsset>(),
    ControlOperationDeclaration::of::<RelocateAsset>(),
    ControlOperationDeclaration::of::<DeleteAsset>(),
    ControlOperationDeclaration::of::<SetAssetSettings>(),
    ControlOperationDeclaration::of::<ReplaceAsset>(),
    ControlOperationDeclaration::of::<CreateComp>(),
    ControlOperationDeclaration::of::<DeleteComp>(),
    ControlOperationDeclaration::of::<SetCompDisplayName>(),
    ControlOperationDeclaration::of::<AddDependency>(),
    ControlOperationDeclaration::of::<UpdateDependency>(),
    ControlOperationDeclaration::of::<ListDependencies>(),
    ControlOperationDeclaration::of::<RemoveDependency>(),
    ControlOperationDeclaration::of::<UseDependencyComp>(),
    ControlOperationDeclaration::of::<ListProjectFiles>(),
    ControlOperationDeclaration::of::<ReadProjectFile>(),
    ControlOperationDeclaration::of::<CreateNodeFile>(),
    ControlOperationDeclaration::of::<CreateNodeUiElement>(),
    ControlOperationDeclaration::of::<WriteProjectFile>(),
    ControlOperationDeclaration::of::<CheckProjectCode>(),
    ControlOperationDeclaration::of::<ListPinTypes>(),
    ControlOperationDeclaration::of::<ListNodeTypes>(),
    ControlOperationDeclaration::of::<DescribeNodeTypes>(),
    ControlOperationDeclaration::of::<SetNodeTypeGroup>(),
    ControlOperationDeclaration::of::<ListProjectViews>(),
    ControlOperationDeclaration::of::<ListProjectNodeUiElements>(),
    ControlOperationDeclaration::of::<ImportProject>(),
    ControlOperationDeclaration::of::<Logs>(),
    ControlOperationDeclaration::of::<OpenViewer>(),
    ControlOperationDeclaration::of::<CloseViewer>(),
    ControlOperationDeclaration::of::<SetProjectClockScale>(),
    ControlOperationDeclaration::of::<SetProjectTimeHeld>(),
    ControlOperationDeclaration::of::<ReportPresentation>(),
    ControlOperationDeclaration::of::<CreateProject>(),
    ControlOperationDeclaration::of::<ListSamples>(),
    ControlOperationDeclaration::of::<RefreshFragments>(),
    ControlOperationDeclaration::of::<Undo>(),
    ControlOperationDeclaration::of::<Redo>(),
    ControlOperationDeclaration::of::<ListPendingChanges>(),
    ControlOperationDeclaration::of::<AcceptChange>(),
    ControlOperationDeclaration::of::<UndoChange>(),
    ControlOperationDeclaration::of::<PutBackChangeValues>(),
    ControlOperationDeclaration::of::<DuplicateProjectBeforeChange>(),
];

/// One call of a registered operation with its parsed params; a dispatcher matches on it
/// exhaustively, so an operation added here and not served is a compile error.
#[derive(Debug)]
pub enum ControlOperationCall {
    /// A `discover` call.
    Discover(DiscoverRequest),
    /// A `subscribe_project_changes` call.
    SubscribeProjectChanges(SubscribeProjectChangesRequest),
    /// A `subscribe_graph_changes` call.
    SubscribeGraphChanges(SubscribeGraphChangesRequest),
    /// A `subscribe_input_value_changes` call.
    SubscribeInputValueChanges(SubscribeInputValueChangesRequest),
    /// A `subscribe_live_performance` call.
    SubscribeLivePerformance(SubscribeLivePerformanceRequest),
    /// A `subscribe_finished_pictures` call.
    SubscribeFinishedPictures(SubscribeFinishedPicturesRequest),
    /// A `read_project_tick` call.
    ReadProjectTick(ReadProjectTickRequest),
    /// A `read_past_hour` call.
    ReadPastHour(ReadPastHourRequest),
    /// A `subscribe_project_action_changes` call.
    SubscribeProjectActionChanges(SubscribeProjectActionChangesRequest),
    /// A `subscribe_project_log_records` call.
    SubscribeProjectLogRecords(SubscribeProjectLogRecordsRequest),
    /// A `describe_runtime` call.
    DescribeRuntime(DescribeRuntimeRequest),
    /// A `list_audio_capture_devices` call.
    ListAudioCaptureDevices(ListAudioCaptureDevicesRequest),
    /// A `list_video_capture_devices` call.
    ListVideoCaptureDevices(ListVideoCaptureDevicesRequest),
    /// A `start_recording` call.
    StartRecording(StartRecordingRequest),
    /// An `add_recording_marker` call.
    AddRecordingMarker(AddRecordingMarkerRequest),
    /// A `stop_recording` call.
    StopRecording(StopRecordingRequest),
    /// A `list_recordings` call.
    ListRecordings(ListRecordingsRequest),
    /// A `change_recording` call.
    ChangeRecording(ChangeRecordingRequest),
    /// An `export_recording` call.
    ExportRecording(ExportRecordingRequest),
    /// A `delete_recording` call.
    DeleteRecording(DeleteRecordingRequest),
    /// A `list_recorded_runs` call.
    ListRecordedRuns(ListRecordedRunsRequest),
    /// A `total_recorded_runs_by_node` call.
    TotalRecordedRunsByNode(TotalRecordedRunsByNodeRequest),
    /// A `total_recorded_blocks` call.
    TotalRecordedBlocks(TotalRecordedBlocksRequest),
    /// A `total_recorded_meshes` call.
    TotalRecordedMeshes(TotalRecordedMeshesRequest),
    /// A `compare_recordings` call.
    CompareRecordings(CompareRecordingsRequest),
    /// A `find_recorded_block` call.
    FindRecordedBlock(FindRecordedBlockRequest),
    /// A `list_recorded_log_lines` call.
    ListRecordedLogLines(ListRecordedLogLinesRequest),
    /// A `query_recording` call.
    QueryRecording(QueryRecordingRequest),
    /// A `read_recording_stretch` call.
    ReadRecordingStretch(ReadRecordingStretchRequest),
    /// A `read_recording_pictures` call.
    ReadRecordingPictures(ReadRecordingPicturesRequest),
    /// A `list_late_pictures` call.
    ListLatePictures(ListLatePicturesRequest),
    /// A `read_recorded_block` call.
    ReadRecordedBlock(ReadRecordedBlockRequest),
    /// A `change_recording_limits` call.
    ChangeRecordingLimits(ChangeRecordingLimitsRequest),
    /// A `subscribe_recording_changes` call.
    SubscribeRecordingChanges(SubscribeRecordingChangesRequest),
    /// A `list_external_controls` call.
    ListExternalControls(ListExternalControlsRequest),
    /// A `learn_external_control` call.
    LearnExternalControl(LearnExternalControlRequest),
    /// A `set_external_control_binding` call.
    SetExternalControlBinding(SetExternalControlBindingRequest),
    /// A `remove_external_control_binding` call.
    RemoveExternalControlBinding(RemoveExternalControlBindingRequest),
    /// A `set_osc_listening` call.
    SetOscListening(SetOscListeningRequest),
    /// A `report_external_control_move` call.
    ReportExternalControlMove(ReportExternalControlMoveRequest),
    /// A `set_remote_events` call.
    SetRemoteEvents(SetRemoteEventsRequest),
    /// A `list_open_projects` call.
    ListOpenProjects(ListOpenProjectsRequest),
    /// A `graph` call.
    Graph(GraphRequest),
    /// A `transact` call.
    Transact(TransactRequest),
    /// An `add_node` call.
    AddNode(AddNodeRequest),
    /// A `connect` call.
    Connect(OneLinkGraphEditRequest),
    /// A `check_link` call.
    CheckLink(CheckLinkRequest),
    /// A `check_link_candidates` call.
    CheckLinkCandidates(CheckLinkCandidatesRequest),
    /// A `import_graph_generator` call.
    ImportGraphGenerator(ImportGraphGeneratorRequest),
    /// A `remove_node` call.
    RemoveNode(OneNodeGraphEditRequest),
    /// A `disconnect` call.
    Disconnect(OneLinkGraphEditRequest),
    /// A `set_node_input_value` call.
    SetNodeInputValue(SetNodeInputValueRequest),
    /// A `rename_node` call.
    RenameNode(RenameNodeRequest),
    /// A `set_studio_fields` call.
    SetStudioFields(SetStudioFieldsRequest),
    /// A `add_group` call.
    AddGroup(AddGroupRequest),
    /// A `set_group_fields` call.
    SetGroupFields(SetGroupFieldsRequest),
    /// A `collapse_selection_into_subgraph` call.
    CollapseSelectionIntoSubgraph(CollapseSelectionIntoSubgraphRequest),
    /// A `unlock_subgraph` call.
    UnlockSubgraph(UnlockSubgraphRequest),
    /// A `add_note` call.
    AddNote(AddNoteRequest),
    /// A `set_note_fields` call.
    SetNoteFields(SetNoteFieldsRequest),
    /// A `remove_note` call.
    RemoveNote(RemoveNoteRequest),
    /// A `remove_group` call.
    RemoveGroup(RemoveGroupRequest),
    /// An `open_project` call.
    OpenProject(OpenOrReloadProjectRequest),
    /// A `reload_project` call.
    ReloadProject(OpenOrReloadProjectRequest),
    /// A `close_project` call.
    CloseProject(OneProjectByItsDirectoryRequest),
    /// A `remove_project` call.
    RemoveProject(OneProjectByItsDirectoryRequest),
    /// A `describe_project_action` call.
    DescribeProjectAction(OneProjectActionRequest),
    /// A `cancel_project_action` call.
    CancelProjectAction(OneProjectActionRequest),
    /// A `rename_project` call.
    RenameProject(RenameProjectRequest),
    /// A `set_project_description` call.
    SetProjectDescription(SetProjectDescriptionRequest),
    /// A `set_project_cover` call.
    SetProjectCover(SetProjectCoverRequest),
    /// A `set_project_ocio` call.
    SetProjectOcio(SetProjectOcioRequest),
    /// A `list_color_spaces` call.
    ListColorSpaces(OneProjectByItsDirectoryRequest),
    /// A `duplicate_project` call.
    DuplicateProject(DuplicateProjectRequest),
    /// A `delete_project` call.
    DeleteProject(OneProjectByItsDirectoryRequest),
    /// A `list_assets` call.
    ListAssets(ListAssetsRequest),
    ListComps(ListCompsRequest),
    /// A `read_project_changes` call.
    ReadProjectChanges(ReadProjectChangesRequest),
    /// A `describe_asset` call.
    DescribeAsset(DescribeAssetRequest),
    /// A `read_asset_preview` call.
    ReadAssetPreview(ReadAssetPreviewRequest),
    /// A `import_asset` call.
    ImportAsset(ImportAssetRequest),
    /// A `relocate_asset` call.
    RelocateAsset(RelocateAssetRequest),
    /// A `delete_asset` call.
    DeleteAsset(DeleteAssetRequest),
    /// A `set_asset_settings` call.
    SetAssetSettings(SetAssetSettingsRequest),
    /// A `replace_asset` call.
    ReplaceAsset(ReplaceAssetRequest),
    /// A `create_comp` call.
    CreateComp(CreateCompRequest),
    /// A `delete_comp` call.
    DeleteComp(DeleteCompRequest),
    /// A `set_comp_display_name` call.
    SetCompDisplayName(SetCompDisplayNameRequest),
    /// A `add_dependency` call.
    AddDependency(AddDependencyRequest),
    /// A `update_dependency` call.
    UpdateDependency(UpdateDependencyRequest),
    /// A `list_dependencies` call.
    ListDependencies(ListDependenciesRequest),
    /// A `remove_dependency` call.
    RemoveDependency(RemoveDependencyRequest),
    /// A `use_dependency_comp` call.
    UseDependencyComp(UseDependencyCompRequest),
    /// A `list_project_files` call.
    ListProjectFiles(ListProjectFilesRequest),
    /// A `read_project_file` call.
    ReadProjectFile(ReadProjectFileRequest),
    /// A `create_node_file` call.
    CreateNodeFile(CreateNodeFileRequest),
    /// A `create_node_ui_element` call.
    CreateNodeUiElement(CreateNodeUiElementRequest),
    /// A `write_project_file` call.
    WriteProjectFile(WriteProjectFileRequest),
    /// A `check_project_code` call.
    CheckProjectCode(CheckProjectCodeRequest),
    /// A `list_pin_types` call.
    ListPinTypes(ListPinTypesRequest),
    /// A `list_node_types` call.
    ListNodeTypes(ListNodeTypesRequest),
    /// A `describe_node_types` call.
    DescribeNodeTypes(DescribeNodeTypesRequest),
    /// A `set_node_type_group` call.
    SetNodeTypeGroup(SetNodeTypeGroupRequest),
    /// A `list_project_views` call.
    ListProjectViews(ListProjectViewsRequest),
    /// A `list_project_node_ui_elements` call.
    ListProjectNodeUiElements(ListProjectNodeUiElementsRequest),
    /// A `import_project` call.
    ImportProject(ImportProjectRequest),
    /// A `logs` call.
    Logs(LogsRequest),
    /// A `open_viewer` call.
    OpenViewer(OpenViewerRequest),
    /// A `close_viewer` call.
    CloseViewer(CloseViewerRequest),
    /// A `set_project_clock_scale` call.
    SetProjectClockScale(SetProjectClockScaleRequest),
    /// A `set_project_time_held` call.
    SetProjectTimeHeld(SetProjectTimeHeldRequest),
    /// A `report_presentation` call.
    ReportPresentation(ReportPresentationRequest),
    /// A `create_project` call.
    CreateProject(CreateProjectRequest),
    /// A `list_samples` call.
    ListSamples(ListSamplesRequest),
    /// A `refresh_fragments` call.
    RefreshFragments(RefreshFragmentsRequest),
    /// A `undo` call.
    Undo(UndoOrRedoRequest),
    /// A `redo` call.
    Redo(UndoOrRedoRequest),
    /// A `list_pending_changes` call.
    ListPendingChanges(OneProjectByItsDirectoryRequest),
    /// An `accept_change` call.
    AcceptChange(AcceptOrUndoChangeRequest),
    /// A `undo_change` call.
    UndoChange(AcceptOrUndoChangeRequest),
    /// A `put_back_change_values` call.
    PutBackChangeValues(PutBackChangeValuesRequest),
    /// A `duplicate_project_before_change` call.
    DuplicateProjectBeforeChange(DuplicateProjectBeforeChangeRequest),
}

/// Why a method and its params do not make a call.
#[derive(Debug, PartialEq, Eq)]
pub enum ControlOperationCallParseRefusal {
    /// No registered operation has the method name.
    NoSuchMethod {
        /// The method name as sent.
        method_name: String,
    },
    /// The params do not match the operation's request.
    InvalidParams {
        /// The method name.
        method_name: &'static str,
        /// What the request's parse said.
        why: String,
        /// The JSON pointer of the value the parse stopped at; absent when it stopped at the
        /// params as a whole.
        params_pointer: Option<String>,
    },
}

impl std::fmt::Display for ControlOperationCallParseRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSuchMethod { method_name } => {
                write!(
                    formatter,
                    "the runtime serves no operation named `{method_name}`"
                )
            }
            Self::InvalidParams {
                method_name, why, ..
            } => {
                write!(
                    formatter,
                    "`{method_name}`'s params do not match its request: {why}"
                )
            }
        }
    }
}

impl ControlOperationCall {
    /// The call `method_name` names with `params`; absent params read as `{}`.
    pub fn parse(
        method_name: &str,
        params: Option<Value>,
    ) -> Result<Self, ControlOperationCallParseRefusal> {
        let params = params.unwrap_or_else(|| Value::Object(Default::default()));
        match method_name {
            Discover::METHOD_NAME => the_request_of::<Discover>(params).map(Self::Discover),
            SubscribeProjectChanges::METHOD_NAME => {
                the_request_of::<SubscribeProjectChanges>(params).map(Self::SubscribeProjectChanges)
            }
            SubscribeGraphChanges::METHOD_NAME => {
                the_request_of::<SubscribeGraphChanges>(params).map(Self::SubscribeGraphChanges)
            }
            SubscribeLivePerformance::METHOD_NAME => {
                the_request_of::<SubscribeLivePerformance>(params)
                    .map(Self::SubscribeLivePerformance)
            }
            SubscribeFinishedPictures::METHOD_NAME => {
                the_request_of::<SubscribeFinishedPictures>(params)
                    .map(Self::SubscribeFinishedPictures)
            }
            ReadProjectTick::METHOD_NAME => {
                the_request_of::<ReadProjectTick>(params).map(Self::ReadProjectTick)
            }
            ReadPastHour::METHOD_NAME => {
                the_request_of::<ReadPastHour>(params).map(Self::ReadPastHour)
            }
            SubscribeInputValueChanges::METHOD_NAME => {
                the_request_of::<SubscribeInputValueChanges>(params)
                    .map(Self::SubscribeInputValueChanges)
            }
            SubscribeProjectActionChanges::METHOD_NAME => {
                the_request_of::<SubscribeProjectActionChanges>(params)
                    .map(Self::SubscribeProjectActionChanges)
            }
            SubscribeProjectLogRecords::METHOD_NAME => {
                the_request_of::<SubscribeProjectLogRecords>(params)
                    .map(Self::SubscribeProjectLogRecords)
            }
            DescribeRuntime::METHOD_NAME => {
                the_request_of::<DescribeRuntime>(params).map(Self::DescribeRuntime)
            }
            ListAudioCaptureDevices::METHOD_NAME => {
                the_request_of::<ListAudioCaptureDevices>(params).map(Self::ListAudioCaptureDevices)
            }
            ListVideoCaptureDevices::METHOD_NAME => {
                the_request_of::<ListVideoCaptureDevices>(params).map(Self::ListVideoCaptureDevices)
            }
            StartRecording::METHOD_NAME => {
                the_request_of::<StartRecording>(params).map(Self::StartRecording)
            }
            AddRecordingMarker::METHOD_NAME => {
                the_request_of::<AddRecordingMarker>(params).map(Self::AddRecordingMarker)
            }
            StopRecording::METHOD_NAME => {
                the_request_of::<StopRecording>(params).map(Self::StopRecording)
            }
            ListRecordings::METHOD_NAME => {
                the_request_of::<ListRecordings>(params).map(Self::ListRecordings)
            }
            ChangeRecording::METHOD_NAME => {
                the_request_of::<ChangeRecording>(params).map(Self::ChangeRecording)
            }
            ExportRecording::METHOD_NAME => {
                the_request_of::<ExportRecording>(params).map(Self::ExportRecording)
            }
            DeleteRecording::METHOD_NAME => {
                the_request_of::<DeleteRecording>(params).map(Self::DeleteRecording)
            }
            ListRecordedRuns::METHOD_NAME => {
                the_request_of::<ListRecordedRuns>(params).map(Self::ListRecordedRuns)
            }
            TotalRecordedRunsByNode::METHOD_NAME => {
                the_request_of::<TotalRecordedRunsByNode>(params).map(Self::TotalRecordedRunsByNode)
            }
            TotalRecordedBlocks::METHOD_NAME => {
                the_request_of::<TotalRecordedBlocks>(params).map(Self::TotalRecordedBlocks)
            }
            TotalRecordedMeshes::METHOD_NAME => {
                the_request_of::<TotalRecordedMeshes>(params).map(Self::TotalRecordedMeshes)
            }
            CompareRecordings::METHOD_NAME => {
                the_request_of::<CompareRecordings>(params).map(Self::CompareRecordings)
            }
            FindRecordedBlock::METHOD_NAME => {
                the_request_of::<FindRecordedBlock>(params).map(Self::FindRecordedBlock)
            }
            ListRecordedLogLines::METHOD_NAME => {
                the_request_of::<ListRecordedLogLines>(params).map(Self::ListRecordedLogLines)
            }
            QueryRecording::METHOD_NAME => {
                the_request_of::<QueryRecording>(params).map(Self::QueryRecording)
            }
            ReadRecordedBlock::METHOD_NAME => {
                the_request_of::<ReadRecordedBlock>(params).map(Self::ReadRecordedBlock)
            }
            ReadRecordingPictures::METHOD_NAME => {
                the_request_of::<ReadRecordingPictures>(params).map(Self::ReadRecordingPictures)
            }
            ListLatePictures::METHOD_NAME => {
                the_request_of::<ListLatePictures>(params).map(Self::ListLatePictures)
            }
            ReadRecordingStretch::METHOD_NAME => {
                the_request_of::<ReadRecordingStretch>(params).map(Self::ReadRecordingStretch)
            }
            ChangeRecordingLimits::METHOD_NAME => {
                the_request_of::<ChangeRecordingLimits>(params).map(Self::ChangeRecordingLimits)
            }
            ListExternalControls::METHOD_NAME => {
                the_request_of::<ListExternalControls>(params).map(Self::ListExternalControls)
            }
            LearnExternalControl::METHOD_NAME => {
                the_request_of::<LearnExternalControl>(params).map(Self::LearnExternalControl)
            }
            SetExternalControlBinding::METHOD_NAME => {
                the_request_of::<SetExternalControlBinding>(params)
                    .map(Self::SetExternalControlBinding)
            }
            RemoveExternalControlBinding::METHOD_NAME => {
                the_request_of::<RemoveExternalControlBinding>(params)
                    .map(Self::RemoveExternalControlBinding)
            }
            SetRemoteEvents::METHOD_NAME => {
                the_request_of::<SetRemoteEvents>(params).map(Self::SetRemoteEvents)
            }
            SetOscListening::METHOD_NAME => {
                the_request_of::<SetOscListening>(params).map(Self::SetOscListening)
            }
            ReportExternalControlMove::METHOD_NAME => {
                the_request_of::<ReportExternalControlMove>(params)
                    .map(Self::ReportExternalControlMove)
            }
            SubscribeRecordingChanges::METHOD_NAME => {
                the_request_of::<SubscribeRecordingChanges>(params)
                    .map(Self::SubscribeRecordingChanges)
            }
            ListOpenProjects::METHOD_NAME => {
                the_request_of::<ListOpenProjects>(params).map(Self::ListOpenProjects)
            }
            Graph::METHOD_NAME => the_request_of::<Graph>(params).map(Self::Graph),
            Transact::METHOD_NAME => the_request_of::<Transact>(params).map(Self::Transact),
            AddNode::METHOD_NAME => the_request_of::<AddNode>(params).map(Self::AddNode),
            Connect::METHOD_NAME => the_request_of::<Connect>(params).map(Self::Connect),
            CheckLink::METHOD_NAME => the_request_of::<CheckLink>(params).map(Self::CheckLink),
            CheckLinkCandidates::METHOD_NAME => {
                the_request_of::<CheckLinkCandidates>(params).map(Self::CheckLinkCandidates)
            }
            ImportGraphGenerator::METHOD_NAME => {
                the_request_of::<ImportGraphGenerator>(params).map(Self::ImportGraphGenerator)
            }
            RemoveNode::METHOD_NAME => the_request_of::<RemoveNode>(params).map(Self::RemoveNode),
            Disconnect::METHOD_NAME => the_request_of::<Disconnect>(params).map(Self::Disconnect),
            SetNodeInputValue::METHOD_NAME => {
                the_request_of::<SetNodeInputValue>(params).map(Self::SetNodeInputValue)
            }
            RenameNode::METHOD_NAME => the_request_of::<RenameNode>(params).map(Self::RenameNode),
            SetStudioFields::METHOD_NAME => {
                the_request_of::<SetStudioFields>(params).map(Self::SetStudioFields)
            }
            AddGroup::METHOD_NAME => the_request_of::<AddGroup>(params).map(Self::AddGroup),
            SetGroupFields::METHOD_NAME => {
                the_request_of::<SetGroupFields>(params).map(Self::SetGroupFields)
            }
            CollapseSelectionIntoSubgraph::METHOD_NAME => {
                the_request_of::<CollapseSelectionIntoSubgraph>(params)
                    .map(Self::CollapseSelectionIntoSubgraph)
            }
            UnlockSubgraph::METHOD_NAME => {
                the_request_of::<UnlockSubgraph>(params).map(Self::UnlockSubgraph)
            }
            AddNote::METHOD_NAME => the_request_of::<AddNote>(params).map(Self::AddNote),
            SetNoteFields::METHOD_NAME => {
                the_request_of::<SetNoteFields>(params).map(Self::SetNoteFields)
            }
            RemoveNote::METHOD_NAME => the_request_of::<RemoveNote>(params).map(Self::RemoveNote),
            RemoveGroup::METHOD_NAME => {
                the_request_of::<RemoveGroup>(params).map(Self::RemoveGroup)
            }
            OpenProject::METHOD_NAME => {
                the_request_of::<OpenProject>(params).map(Self::OpenProject)
            }
            ReloadProject::METHOD_NAME => {
                the_request_of::<ReloadProject>(params).map(Self::ReloadProject)
            }
            CloseProject::METHOD_NAME => {
                the_request_of::<CloseProject>(params).map(Self::CloseProject)
            }
            RemoveProject::METHOD_NAME => {
                the_request_of::<RemoveProject>(params).map(Self::RemoveProject)
            }
            DescribeProjectAction::METHOD_NAME => {
                the_request_of::<DescribeProjectAction>(params).map(Self::DescribeProjectAction)
            }
            CancelProjectAction::METHOD_NAME => {
                the_request_of::<CancelProjectAction>(params).map(Self::CancelProjectAction)
            }
            RenameProject::METHOD_NAME => {
                the_request_of::<RenameProject>(params).map(Self::RenameProject)
            }
            SetProjectDescription::METHOD_NAME => {
                the_request_of::<SetProjectDescription>(params).map(Self::SetProjectDescription)
            }
            SetProjectCover::METHOD_NAME => {
                the_request_of::<SetProjectCover>(params).map(Self::SetProjectCover)
            }
            SetProjectOcio::METHOD_NAME => {
                the_request_of::<SetProjectOcio>(params).map(Self::SetProjectOcio)
            }
            ListColorSpaces::METHOD_NAME => {
                the_request_of::<ListColorSpaces>(params).map(Self::ListColorSpaces)
            }
            DuplicateProject::METHOD_NAME => {
                the_request_of::<DuplicateProject>(params).map(Self::DuplicateProject)
            }
            DeleteProject::METHOD_NAME => {
                the_request_of::<DeleteProject>(params).map(Self::DeleteProject)
            }
            ListAssets::METHOD_NAME => the_request_of::<ListAssets>(params).map(Self::ListAssets),
            ListComps::METHOD_NAME => the_request_of::<ListComps>(params).map(Self::ListComps),
            ReadProjectChanges::METHOD_NAME => {
                the_request_of::<ReadProjectChanges>(params).map(Self::ReadProjectChanges)
            }
            DescribeAsset::METHOD_NAME => {
                the_request_of::<DescribeAsset>(params).map(Self::DescribeAsset)
            }
            ReadAssetPreview::METHOD_NAME => {
                the_request_of::<ReadAssetPreview>(params).map(Self::ReadAssetPreview)
            }
            ImportAsset::METHOD_NAME => {
                the_request_of::<ImportAsset>(params).map(Self::ImportAsset)
            }
            RelocateAsset::METHOD_NAME => {
                the_request_of::<RelocateAsset>(params).map(Self::RelocateAsset)
            }
            DeleteAsset::METHOD_NAME => {
                the_request_of::<DeleteAsset>(params).map(Self::DeleteAsset)
            }
            SetAssetSettings::METHOD_NAME => {
                the_request_of::<SetAssetSettings>(params).map(Self::SetAssetSettings)
            }
            ReplaceAsset::METHOD_NAME => {
                the_request_of::<ReplaceAsset>(params).map(Self::ReplaceAsset)
            }
            CreateComp::METHOD_NAME => the_request_of::<CreateComp>(params).map(Self::CreateComp),
            DeleteComp::METHOD_NAME => the_request_of::<DeleteComp>(params).map(Self::DeleteComp),
            SetCompDisplayName::METHOD_NAME => {
                the_request_of::<SetCompDisplayName>(params).map(Self::SetCompDisplayName)
            }
            AddDependency::METHOD_NAME => {
                the_request_of::<AddDependency>(params).map(Self::AddDependency)
            }
            UpdateDependency::METHOD_NAME => {
                the_request_of::<UpdateDependency>(params).map(Self::UpdateDependency)
            }
            ListDependencies::METHOD_NAME => {
                the_request_of::<ListDependencies>(params).map(Self::ListDependencies)
            }
            RemoveDependency::METHOD_NAME => {
                the_request_of::<RemoveDependency>(params).map(Self::RemoveDependency)
            }
            UseDependencyComp::METHOD_NAME => {
                the_request_of::<UseDependencyComp>(params).map(Self::UseDependencyComp)
            }
            ListProjectFiles::METHOD_NAME => {
                the_request_of::<ListProjectFiles>(params).map(Self::ListProjectFiles)
            }
            ReadProjectFile::METHOD_NAME => {
                the_request_of::<ReadProjectFile>(params).map(Self::ReadProjectFile)
            }
            CreateNodeFile::METHOD_NAME => {
                the_request_of::<CreateNodeFile>(params).map(Self::CreateNodeFile)
            }
            CreateNodeUiElement::METHOD_NAME => {
                the_request_of::<CreateNodeUiElement>(params).map(Self::CreateNodeUiElement)
            }
            WriteProjectFile::METHOD_NAME => {
                the_request_of::<WriteProjectFile>(params).map(Self::WriteProjectFile)
            }
            CheckProjectCode::METHOD_NAME => {
                the_request_of::<CheckProjectCode>(params).map(Self::CheckProjectCode)
            }
            ListPinTypes::METHOD_NAME => {
                the_request_of::<ListPinTypes>(params).map(Self::ListPinTypes)
            }
            ListNodeTypes::METHOD_NAME => {
                the_request_of::<ListNodeTypes>(params).map(Self::ListNodeTypes)
            }
            DescribeNodeTypes::METHOD_NAME => {
                the_request_of::<DescribeNodeTypes>(params).map(Self::DescribeNodeTypes)
            }
            SetNodeTypeGroup::METHOD_NAME => {
                the_request_of::<SetNodeTypeGroup>(params).map(Self::SetNodeTypeGroup)
            }
            ListProjectViews::METHOD_NAME => {
                the_request_of::<ListProjectViews>(params).map(Self::ListProjectViews)
            }
            ListProjectNodeUiElements::METHOD_NAME => {
                the_request_of::<ListProjectNodeUiElements>(params)
                    .map(Self::ListProjectNodeUiElements)
            }
            ImportProject::METHOD_NAME => {
                the_request_of::<ImportProject>(params).map(Self::ImportProject)
            }
            Logs::METHOD_NAME => the_request_of::<Logs>(params).map(Self::Logs),
            OpenViewer::METHOD_NAME => the_request_of::<OpenViewer>(params).map(Self::OpenViewer),
            CloseViewer::METHOD_NAME => {
                the_request_of::<CloseViewer>(params).map(Self::CloseViewer)
            }
            SetProjectClockScale::METHOD_NAME => {
                the_request_of::<SetProjectClockScale>(params).map(Self::SetProjectClockScale)
            }
            SetProjectTimeHeld::METHOD_NAME => {
                the_request_of::<SetProjectTimeHeld>(params).map(Self::SetProjectTimeHeld)
            }
            ReportPresentation::METHOD_NAME => {
                the_request_of::<ReportPresentation>(params).map(Self::ReportPresentation)
            }
            CreateProject::METHOD_NAME => {
                the_request_of::<CreateProject>(params).map(Self::CreateProject)
            }
            ListSamples::METHOD_NAME => {
                the_request_of::<ListSamples>(params).map(Self::ListSamples)
            }
            RefreshFragments::METHOD_NAME => {
                the_request_of::<RefreshFragments>(params).map(Self::RefreshFragments)
            }
            Undo::METHOD_NAME => the_request_of::<Undo>(params).map(Self::Undo),
            Redo::METHOD_NAME => the_request_of::<Redo>(params).map(Self::Redo),
            ListPendingChanges::METHOD_NAME => {
                the_request_of::<ListPendingChanges>(params).map(Self::ListPendingChanges)
            }
            AcceptChange::METHOD_NAME => {
                the_request_of::<AcceptChange>(params).map(Self::AcceptChange)
            }
            UndoChange::METHOD_NAME => the_request_of::<UndoChange>(params).map(Self::UndoChange),
            PutBackChangeValues::METHOD_NAME => {
                the_request_of::<PutBackChangeValues>(params).map(Self::PutBackChangeValues)
            }
            DuplicateProjectBeforeChange::METHOD_NAME => {
                the_request_of::<DuplicateProjectBeforeChange>(params)
                    .map(Self::DuplicateProjectBeforeChange)
            }
            unknown => Err(ControlOperationCallParseRefusal::NoSuchMethod {
                method_name: unknown.to_owned(),
            }),
        }
    }

    /// The method name of the operation called.
    pub fn method_name(&self) -> &'static str {
        match self {
            Self::Discover(_) => Discover::METHOD_NAME,
            Self::SubscribeProjectChanges(_) => SubscribeProjectChanges::METHOD_NAME,
            Self::SubscribeProjectLogRecords(_) => SubscribeProjectLogRecords::METHOD_NAME,
            Self::SubscribeGraphChanges(_) => SubscribeGraphChanges::METHOD_NAME,
            Self::SubscribeFinishedPictures(_) => SubscribeFinishedPictures::METHOD_NAME,
            Self::ReadProjectTick(_) => ReadProjectTick::METHOD_NAME,
            Self::ReadPastHour(_) => ReadPastHour::METHOD_NAME,
            Self::SubscribeLivePerformance(_) => SubscribeLivePerformance::METHOD_NAME,
            Self::SubscribeInputValueChanges(_) => SubscribeInputValueChanges::METHOD_NAME,
            Self::SubscribeProjectActionChanges(_) => SubscribeProjectActionChanges::METHOD_NAME,
            Self::DescribeRuntime(_) => DescribeRuntime::METHOD_NAME,
            Self::ListAudioCaptureDevices(_) => ListAudioCaptureDevices::METHOD_NAME,
            Self::ListVideoCaptureDevices(_) => ListVideoCaptureDevices::METHOD_NAME,
            Self::StartRecording(_) => StartRecording::METHOD_NAME,
            Self::AddRecordingMarker(_) => AddRecordingMarker::METHOD_NAME,
            Self::StopRecording(_) => StopRecording::METHOD_NAME,
            Self::ListRecordings(_) => ListRecordings::METHOD_NAME,
            Self::ChangeRecording(_) => ChangeRecording::METHOD_NAME,
            Self::ExportRecording(_) => ExportRecording::METHOD_NAME,
            Self::DeleteRecording(_) => DeleteRecording::METHOD_NAME,
            Self::ListRecordedRuns(_) => ListRecordedRuns::METHOD_NAME,
            Self::TotalRecordedRunsByNode(_) => TotalRecordedRunsByNode::METHOD_NAME,
            Self::TotalRecordedBlocks(_) => TotalRecordedBlocks::METHOD_NAME,
            Self::TotalRecordedMeshes(_) => TotalRecordedMeshes::METHOD_NAME,
            Self::CompareRecordings(_) => CompareRecordings::METHOD_NAME,
            Self::FindRecordedBlock(_) => FindRecordedBlock::METHOD_NAME,
            Self::ListRecordedLogLines(_) => ListRecordedLogLines::METHOD_NAME,
            Self::QueryRecording(_) => QueryRecording::METHOD_NAME,
            Self::ReadRecordingStretch(_) => ReadRecordingStretch::METHOD_NAME,
            Self::ReadRecordingPictures(_) => ReadRecordingPictures::METHOD_NAME,
            Self::ListLatePictures(_) => ListLatePictures::METHOD_NAME,
            Self::ReadRecordedBlock(_) => ReadRecordedBlock::METHOD_NAME,
            Self::ChangeRecordingLimits(_) => ChangeRecordingLimits::METHOD_NAME,
            Self::ListExternalControls(_) => ListExternalControls::METHOD_NAME,
            Self::LearnExternalControl(_) => LearnExternalControl::METHOD_NAME,
            Self::SetExternalControlBinding(_) => SetExternalControlBinding::METHOD_NAME,
            Self::RemoveExternalControlBinding(_) => RemoveExternalControlBinding::METHOD_NAME,
            Self::SetOscListening(_) => SetOscListening::METHOD_NAME,
            Self::SetRemoteEvents(_) => SetRemoteEvents::METHOD_NAME,
            Self::ReportExternalControlMove(_) => ReportExternalControlMove::METHOD_NAME,
            Self::SubscribeRecordingChanges(_) => SubscribeRecordingChanges::METHOD_NAME,
            Self::ListOpenProjects(_) => ListOpenProjects::METHOD_NAME,
            Self::Graph(_) => Graph::METHOD_NAME,
            Self::Transact(_) => Transact::METHOD_NAME,
            Self::AddNode(_) => AddNode::METHOD_NAME,
            Self::Connect(_) => Connect::METHOD_NAME,
            Self::CheckLink(_) => CheckLink::METHOD_NAME,
            Self::CheckLinkCandidates(_) => CheckLinkCandidates::METHOD_NAME,
            Self::ImportGraphGenerator(_) => ImportGraphGenerator::METHOD_NAME,
            Self::RemoveNode(_) => RemoveNode::METHOD_NAME,
            Self::Disconnect(_) => Disconnect::METHOD_NAME,
            Self::SetNodeInputValue(_) => SetNodeInputValue::METHOD_NAME,
            Self::RenameNode(_) => RenameNode::METHOD_NAME,
            Self::SetStudioFields(_) => SetStudioFields::METHOD_NAME,
            Self::AddGroup(_) => AddGroup::METHOD_NAME,
            Self::SetGroupFields(_) => SetGroupFields::METHOD_NAME,
            Self::CollapseSelectionIntoSubgraph(_) => CollapseSelectionIntoSubgraph::METHOD_NAME,
            Self::UnlockSubgraph(_) => UnlockSubgraph::METHOD_NAME,
            Self::AddNote(_) => AddNote::METHOD_NAME,
            Self::SetNoteFields(_) => SetNoteFields::METHOD_NAME,
            Self::RemoveNote(_) => RemoveNote::METHOD_NAME,
            Self::RemoveGroup(_) => RemoveGroup::METHOD_NAME,
            Self::OpenProject(_) => OpenProject::METHOD_NAME,
            Self::ReloadProject(_) => ReloadProject::METHOD_NAME,
            Self::CloseProject(_) => CloseProject::METHOD_NAME,
            Self::RemoveProject(_) => RemoveProject::METHOD_NAME,
            Self::DescribeProjectAction(_) => DescribeProjectAction::METHOD_NAME,
            Self::CancelProjectAction(_) => CancelProjectAction::METHOD_NAME,
            Self::RenameProject(_) => RenameProject::METHOD_NAME,
            Self::SetProjectDescription(_) => SetProjectDescription::METHOD_NAME,
            Self::SetProjectCover(_) => SetProjectCover::METHOD_NAME,
            Self::SetProjectOcio(_) => SetProjectOcio::METHOD_NAME,
            Self::ListColorSpaces(_) => ListColorSpaces::METHOD_NAME,
            Self::DuplicateProject(_) => DuplicateProject::METHOD_NAME,
            Self::DeleteProject(_) => DeleteProject::METHOD_NAME,
            Self::ListAssets(_) => ListAssets::METHOD_NAME,
            Self::ListComps(_) => ListComps::METHOD_NAME,
            Self::ReadProjectChanges(_) => ReadProjectChanges::METHOD_NAME,
            Self::DescribeAsset(_) => DescribeAsset::METHOD_NAME,
            Self::ReadAssetPreview(_) => ReadAssetPreview::METHOD_NAME,
            Self::ImportAsset(_) => ImportAsset::METHOD_NAME,
            Self::RelocateAsset(_) => RelocateAsset::METHOD_NAME,
            Self::DeleteAsset(_) => DeleteAsset::METHOD_NAME,
            Self::SetAssetSettings(_) => SetAssetSettings::METHOD_NAME,
            Self::ReplaceAsset(_) => ReplaceAsset::METHOD_NAME,
            Self::CreateComp(_) => CreateComp::METHOD_NAME,
            Self::DeleteComp(_) => DeleteComp::METHOD_NAME,
            Self::SetCompDisplayName(_) => SetCompDisplayName::METHOD_NAME,
            Self::AddDependency(_) => AddDependency::METHOD_NAME,
            Self::UpdateDependency(_) => UpdateDependency::METHOD_NAME,
            Self::ListDependencies(_) => ListDependencies::METHOD_NAME,
            Self::RemoveDependency(_) => RemoveDependency::METHOD_NAME,
            Self::UseDependencyComp(_) => UseDependencyComp::METHOD_NAME,
            Self::ListProjectFiles(_) => ListProjectFiles::METHOD_NAME,
            Self::ReadProjectFile(_) => ReadProjectFile::METHOD_NAME,
            Self::CreateNodeFile(_) => CreateNodeFile::METHOD_NAME,
            Self::CreateNodeUiElement(_) => CreateNodeUiElement::METHOD_NAME,
            Self::WriteProjectFile(_) => WriteProjectFile::METHOD_NAME,
            Self::CheckProjectCode(_) => CheckProjectCode::METHOD_NAME,
            Self::ListPinTypes(_) => ListPinTypes::METHOD_NAME,
            Self::ListNodeTypes(_) => ListNodeTypes::METHOD_NAME,
            Self::DescribeNodeTypes(_) => DescribeNodeTypes::METHOD_NAME,
            Self::SetNodeTypeGroup(_) => SetNodeTypeGroup::METHOD_NAME,
            Self::ListProjectViews(_) => ListProjectViews::METHOD_NAME,
            Self::ListProjectNodeUiElements(_) => ListProjectNodeUiElements::METHOD_NAME,
            Self::ImportProject(_) => ImportProject::METHOD_NAME,
            Self::Logs(_) => Logs::METHOD_NAME,
            Self::OpenViewer(_) => OpenViewer::METHOD_NAME,
            Self::CloseViewer(_) => CloseViewer::METHOD_NAME,
            Self::SetProjectClockScale(_) => SetProjectClockScale::METHOD_NAME,
            Self::SetProjectTimeHeld(_) => SetProjectTimeHeld::METHOD_NAME,
            Self::ReportPresentation(_) => ReportPresentation::METHOD_NAME,
            Self::CreateProject(_) => CreateProject::METHOD_NAME,
            Self::ListSamples(_) => ListSamples::METHOD_NAME,
            Self::RefreshFragments(_) => RefreshFragments::METHOD_NAME,
            Self::Undo(_) => Undo::METHOD_NAME,
            Self::Redo(_) => Redo::METHOD_NAME,
            Self::ListPendingChanges(_) => ListPendingChanges::METHOD_NAME,
            Self::AcceptChange(_) => AcceptChange::METHOD_NAME,
            Self::UndoChange(_) => UndoChange::METHOD_NAME,
            Self::PutBackChangeValues(_) => PutBackChangeValues::METHOD_NAME,
            Self::DuplicateProjectBeforeChange(_) => DuplicateProjectBeforeChange::METHOD_NAME,
        }
    }
}

fn the_request_of<Operation: ControlOperation>(
    params: Value,
) -> Result<Operation::Request, ControlOperationCallParseRefusal> {
    the_params_read_as(params).map_err(|ParamsThatDoNotMatchTheirSchema { pointer, why }| {
        ControlOperationCallParseRefusal::InvalidParams {
            method_name: Operation::METHOD_NAME,
            why,
            params_pointer: pointer,
        }
    })
}

#[cfg(test)]
mod tests;
