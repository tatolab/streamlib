// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Every operation a StreamLib runtime's control plane serves, each declared once by an
//! [`ControlOperation`] impl, and the contract file every adapter, SDK and reference page is
//! generated from.

mod agent_surface;
#[cfg(test)]
mod agent_vocabulary_tests;
mod control_contract_document;
mod control_notification;
mod control_operation;
mod control_operation_refusals;
mod control_operation_requests;
mod control_operation_results;
mod control_operations;
mod control_rest_openapi_document;

pub use agent_surface::{
    AGENT_DISCOVERY_TOOLS, AgentDiscoveryToolDeclaration, AgentOperationDescribed,
    AgentOperationExample, AgentOperationGroup, AgentOperationInItsGroup, AgentToolListed,
    CALL_OPERATION_TOOL_NAME, CallOperationRequest, DESCRIBE_OPERATIONS_TOOL_NAME,
    DescribeOperationsRequest, DescribeOperationsResult, LIST_OPERATION_GROUPS_TOOL_NAME,
    LOCAL_API_MCP_SERVER_INSTRUCTIONS, ListOperationGroupsRequest, ListOperationGroupsResult,
    a_json_schema_carrying_its_own_definitions, the_agent_tool_call_that_reaches,
    the_agent_tools_listed, the_operation_groups_served_to_agents,
    the_operation_served_to_agents_as, the_operations_described_for,
    the_operations_served_to_agents,
};
pub use control_contract_document::{
    CONTROL_CONTRACT_FILE_WORKSPACE_PATH, CONTROL_CONTRACT_VERSION_MISMATCH_ERROR_CODE,
    CONTROL_OPERATION_FAILED_ERROR_CODE, CONTROL_OPERATION_REFUSED_ERROR_CODE,
    JSON_RPC_INVALID_PARAMS_ERROR_CODE, JSON_RPC_INVALID_REQUEST_ERROR_CODE,
    JSON_RPC_METHOD_NOT_FOUND_ERROR_CODE, JSON_RPC_PARSE_ERROR_CODE, OPENRPC_DOCUMENT_VERSION,
    control_contract_document, control_contract_file_contents,
};
pub use control_notification::{
    CONTROL_NOTIFICATIONS, ControlNotification, ControlNotificationDeclaration,
    GraphChangeKindOnTheWire, GraphChanged, GraphChangedNotificationParams, InputValueChanged,
    InputValueChangedNotificationParams, LivePerformanceMeasured, NodeStateOnTheWire,
    PROJECT_LOG_RECORDS_PER_NOTIFICATION, PicturesFinished, ProjectActionChangeKindOnTheWire,
    ProjectActionChanged, ProjectActionChangedNotificationParams, ProjectChangeKindOnTheWire,
    ProjectChanged, ProjectChangedNotificationParams, ProjectLogRecordsWritten,
    ProjectLogRecordsWrittenNotificationParams, RecordingChangeKindOnTheWire, RecordingsChanged,
    RecordingsChangedNotificationParams,
};
pub use control_operation::{
    ControlOperation, ControlOperationAgentToolListing, ControlOperationDeclaration,
    ControlOperationEffect, ControlOperationExample, ControlOperationExposure,
    ControlOperationGroup, ControlOperationStability,
};
pub use control_operation_refusals::{
    ParamsThatDoNotMatchTheirSchema, the_call_that_describes, the_call_that_lists_every_operation,
    the_json_pointer_token_of, the_params_read_as, the_refusal_of_an_unknown_operation,
    the_suggested_call,
};
pub use control_operation_requests::{
    ASSET_ARGUMENT_DESCRIPTION, ASSET_PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION,
    AUTHOR_ARGUMENT_DESCRIPTION, AcceptOrUndoChangeRequest, AddDependencyRequest, AddGroupRequest,
    AddNodeRequest, AddNoteRequest, AddRecordingMarkerRequest, COMP_ASSET_ARGUMENT_DESCRIPTION,
    COMP_DISPLAY_NAME_ARGUMENT_DESCRIPTION, ChangeRecordingLimitsRequest, ChangeRecordingRequest,
    ChangeValueArgument, CheckLinkCandidatesRequest, CheckLinkRequest, CheckProjectCodeRequest,
    CloseViewerRequest, CollapseSelectionIntoSubgraphRequest, CompareRecordingsRequest,
    CreateCompRequest, CreateNodeFileRequest, CreateNodeUiElementRequest, CreateProjectRequest,
    DEFAULT_SECONDS_A_CONTROL_IS_LEARNED_FOR, DeleteAssetRequest, DeleteCompRequest,
    DeleteRecordingRequest, DescribeAssetRequest, DescribeNodeTypesRequest, DescribeRuntimeRequest,
    DiscoverRequest, DisplayViewAViewerAsksFor, DuplicateProjectBeforeChangeRequest,
    DuplicateProjectRequest, ExportRecordingRequest, FindRecordedBlockRequest,
    GRAPH_COMP_ARGUMENT_DESCRIPTION, GRAPH_EDIT_MODE_ARGUMENT_DESCRIPTION, GraphEditMode,
    GraphRequest, IDEMPOTENCY_KEY_ARGUMENT_DESCRIPTION, IMPORT_SOURCE_ARGUMENT_DESCRIPTION,
    IMPORTING_PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION, ImportAssetRequest,
    ImportGraphGeneratorRequest, ImportProjectRequest, ImportRecordingRequest,
    LONGEST_SECONDS_A_CONTROL_IS_LEARNED_FOR, LearnExternalControlRequest, LinkCandidatesAmong,
    LinkCandidatesFrom, ListAssetsRequest, ListAudioCaptureDevicesRequest, ListCompsRequest,
    ListDependenciesRequest, ListExternalControlsRequest, ListLatePicturesRequest,
    ListNodeTypesRequest, ListOpenProjectsRequest, ListPinTypesRequest, ListProjectFilesRequest,
    ListProjectNodeUiElementsRequest, ListProjectViewsRequest, ListRecordedLogLinesRequest,
    ListRecordedRunsRequest, ListRecordingsRequest, ListSamplesRequest,
    ListVideoCaptureDevicesRequest, LogsRequest, NewNodeFileStartingPoint, OneLinkGraphEditRequest,
    OneNodeGraphEditRequest, OneProjectActionRequest, OneProjectByItsDirectoryRequest,
    OpenOrReloadProjectRequest, OpenViewerRequest, PROJECT_ACTION_ARGUMENT_DESCRIPTION,
    PROJECT_ACTION_PROJECT_ARGUMENT_DESCRIPTION, PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION,
    PROJECT_FILE_PATH_ARGUMENT_DESCRIPTION, PROJECT_ID_ARGUMENT_DESCRIPTION,
    ProjectAssetKindArgument, ProjectTransactionAuthorArgument,
    ProjectTransactionAuthorKindArgument, ProjectTransactionRequestArgument,
    PutBackChangeValuesRequest, QueryRecordingRequest, ReadAssetPreviewRequest,
    ReadNodeContentsRequest, ReadPastHourRequest, ReadProjectChangesRequest,
    ReadProjectFileRequest, ReadProjectTickRequest, ReadRecordedBlockRequest,
    ReadRecordingPicturesRequest, ReadRecordingStretchRequest, RefreshFragmentsRequest,
    RelocateAssetRequest, RemoveDependencyRequest, RemoveExternalControlBindingRequest,
    RemoveGroupRequest, RemoveNoteRequest, RenameNodeRequest, RenameProjectRequest,
    ReplaceAssetRequest, ReportExternalControlMoveRequest, ReportPresentationRequest,
    SetAssetSettingsRequest, SetCompDisplayNameRequest, SetExternalControlBindingRequest,
    SetGroupFieldsRequest, SetNodeInputValueRequest, SetNodeTypeGroupRequest, SetNoteFieldsRequest,
    SetOscListeningRequest, SetProjectClockScaleRequest, SetProjectCoverRequest,
    SetProjectDescriptionRequest, SetProjectOcioRequest, SetProjectTimeHeldRequest,
    SetRemoteEventsRequest, SetStudioFieldsRequest, StartRecordingRequest, StopRecordingRequest,
    SubscribeFinishedPicturesRequest, SubscribeGraphChangesRequest,
    SubscribeInputValueChangesRequest, SubscribeLivePerformanceRequest,
    SubscribeProjectActionChangesRequest, SubscribeProjectChangesRequest,
    SubscribeProjectLogRecordsRequest, SubscribeRecordingChangesRequest,
    TotalRecordedBlocksRequest, TotalRecordedMeshesRequest, TotalRecordedRunsByNodeRequest,
    TotalRecordedShaderNumbersRequest, TransactRequest, UndoOrRedoRequest, UnlockSubgraphRequest,
    UpdateDependencyRequest, UseDependencyCompRequest, WriteProjectFileRequest,
};
pub use control_operation_results::{
    ControlContractVersionMismatch, DiscoverResult, OlderSide, SubscribeFinishedPicturesResult,
    SubscribeGraphChangesResult, SubscribeInputValueChangesResult, SubscribeLivePerformanceResult,
    SubscribeProjectActionChangesResult, SubscribeProjectChangesResult,
    SubscribeProjectLogRecordsResult, SubscribeRecordingChangesResult,
};
pub use control_operations::{
    AcceptChange, AddDependency, AddGroup, AddNode, AddNote, AddRecordingMarker,
    CONTROL_CONTRACT_REVISION, CONTROL_CONTRACT_VERSION, CONTROL_OPERATIONS, CancelProjectAction,
    ChangeRecording, ChangeRecordingLimits, CheckLink, CheckLinkCandidates, CheckProjectCode,
    CloseProject, CloseViewer, CollapseSelectionIntoSubgraph, CompareRecordings, Connect,
    ControlOperationCall, ControlOperationCallParseRefusal, CreateComp, CreateNodeFile,
    CreateNodeUiElement, CreateProject, DeleteAsset, DeleteComp, DeleteProject, DeleteRecording,
    DescribeAsset, DescribeNodeTypes, DescribeProjectAction, DescribeRuntime, Disconnect, Discover,
    DuplicateProject, DuplicateProjectBeforeChange, ExportRecording, FindRecordedBlock, Graph,
    ImportAsset, ImportGraphGenerator, ImportProject, ImportRecording, LearnExternalControl,
    ListAssets, ListAudioCaptureDevices, ListColorSpaces, ListComps, ListDependencies,
    ListExternalControls, ListLatePictures, ListNodeTypes, ListOpenProjects, ListPendingChanges,
    ListPinTypes, ListProjectFiles, ListProjectNodeUiElements, ListProjectViews,
    ListRecordedLogLines, ListRecordedRuns, ListRecordings, ListSamples, ListVideoCaptureDevices,
    Logs, OpenProject, OpenViewer, PutBackChangeValues, QueryRecording, ReadAssetPreview,
    ReadNodeContents, ReadPastHour, ReadProjectChanges, ReadProjectFile, ReadProjectTick,
    ReadRecordedBlock, ReadRecordingPictures, ReadRecordingStretch, Redo, RefreshFragments,
    ReloadProject, RelocateAsset, RemoveDependency, RemoveExternalControlBinding, RemoveGroup,
    RemoveNode, RemoveNote, RemoveProject, RenameNode, RenameProject, ReplaceAsset,
    ReportExternalControlMove, ReportPresentation, SetAssetSettings, SetCompDisplayName,
    SetExternalControlBinding, SetGroupFields, SetNodeInputValue, SetNodeTypeGroup, SetNoteFields,
    SetOscListening, SetProjectClockScale, SetProjectCover, SetProjectDescription, SetProjectOcio,
    SetProjectTimeHeld, SetRemoteEvents, SetStudioFields, StartRecording, StopRecording,
    SubscribeFinishedPictures, SubscribeGraphChanges, SubscribeInputValueChanges,
    SubscribeLivePerformance, SubscribeProjectActionChanges, SubscribeProjectChanges,
    SubscribeProjectLogRecords, SubscribeRecordingChanges, TotalRecordedBlocks,
    TotalRecordedMeshes, TotalRecordedRunsByNode, TotalRecordedShaderNumbers, Transact, Undo,
    UndoChange, UnlockSubgraph, UpdateDependency, UseDependencyComp, WriteProjectFile,
};
pub use control_rest_openapi_document::{
    OPENAPI_DOCUMENT_VERSION, control_rest_openapi_document, the_http_status_of_a_control_error,
};
