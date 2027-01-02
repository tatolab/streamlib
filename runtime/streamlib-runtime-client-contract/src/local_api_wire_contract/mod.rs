// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The names a runtime's local API speaks on its socket and its loopback HTTP listener on its
//! port, and the shape of each result a client parses, written once for the runtime that serves
//! them and every client that calls them.

mod audio_capture_device_wire_types;
mod control_operation_refusal_code;
mod external_control_wire_types;
mod finished_picture_wire_types;
mod graph_answer_link_wire_types;
mod graph_answer_node_component_wire_types;
mod graph_answer_wire_types;
mod graph_wire_types;
mod graphics_frames_in_flight;
mod link_check_wire_types;
mod live_performance_wire_types;
mod log_wire_types;
mod node_background_work;
mod node_type_wire_types;
mod node_ui_wire_types;
mod ocio_wire_types;
mod open_project_listing_wire_types;
mod past_hour_wire_types;
mod pending_change_wire_types;
mod performance_recording_wire_types;
mod project_beat;
mod project_beat_source;
mod project_clock_spec;
mod project_code_check_wire_types;
mod project_condition_wire_types;
mod project_wire_types;
mod recorded_graphics_work_wire_type;
mod recorded_meshes_wire_types;
mod recorded_shader_numbers_wire_types;
mod recording_comparison_wire_types;
mod recording_stretch_wire_types;
mod runtime_health_wire_types;
mod video_capture_device_wire_types;

pub use audio_capture_device_wire_types::{
    AudioCaptureDeviceKindOnTheWire, AudioCaptureDeviceOnTheWire, DEFAULT_OUTPUT_MONITOR_DEVICE_ID,
    ListAudioCaptureDevicesToolResult,
};
pub use control_operation_refusal_code::ControlOperationRefusalCode;
pub use external_control_wire_types::{
    DEFAULT_OSC_PORT, DEFAULT_REMOTE_EVENTS_PORT, ExternalControl, ExternalControlBehavior,
    ExternalControlBinding, ExternalControlBindingListed,
    ExternalControlBindingTransactionToolResult, ExternalControlTarget,
    LearnExternalControlToolResult, ListExternalControlsToolResult, MidiControlMessageKind,
    MidiDeviceOnTheWire, OscListeningOnTheWire, RemoteEventsOnTheWire,
    ReportExternalControlMoveToolResult, SetOscListeningToolResult, SetRemoteEventsToolResult,
};
pub use finished_picture_wire_types::{
    FinishedPicturesOnTheWire, NodeOfOneTickOnTheWire, PicturesFinishedOnTheWire,
    ReadProjectTickToolResult,
};
pub use graph_answer_link_wire_types::{
    GraphInterfacePortDirectionOnTheWire, GraphInterfacePortOnTheWire,
    GraphLinkComponentsOnTheWire, GraphLinkMessagesOnTheWire, GraphLinkOnTheWire,
    GraphLinkPortRefOnTheWire, GraphLinkStateComponentOnTheWire, GraphLinkStateOnTheWire,
    GraphVariableOnTheWire, LinkCarriedThroughTheFunctionNodePoolOnTheWire,
};
pub use graph_answer_node_component_wire_types::{
    ElapsedTimesOnTheWire, FunctionNodeHostOnTheWire, FunctionNodePromotionOnTheWire,
    GraphNodeComponentsOnTheWire, HelperProcessRestartsOnTheWire, NodeContentsHeldOnTheWire,
    NodeContentsRowOnTheWire, NodeGraphicsPassOnTheWire, NodeGraphicsTimeOnTheWire,
    NodeInstanceOnTheWire, NodeMetricsOnTheWire, NodeReadyBarrierOnTheWire,
    NodeShutdownChannelOnTheWire, NodeStateOnTheWire, NodeThreadHandleOnTheWire,
    NodeTimingOnTheWire, PropertyDescriptionOnTheWire, PropertyKindOnTheWire,
    ReadNodeContentsToolResult, ShaderNodeFusedGroupOnTheWire, WiredPropertyOnTheWire,
};
pub use graph_answer_wire_types::{
    BundleMemberValueReadOnTheWire, CompThatDoesNotRead, ConfigNodeReferenceEdgeOnTheWire,
    FunctionNodeLanguageOnTheWire, GraphFragmentOnTheWire, GraphNodeKindOnTheWire,
    GraphNodeOnTheWire, GraphNodePortOnTheWire, GraphNodePortsOnTheWire, GraphOnTheWire,
    GraphToolResult, InputValueComesFromOnTheWire, InputValueReadOnTheWire, LabeledNodeGroup,
    MachineWideGraphOnTheWire, PinGroupSlotOnTheWire, PortKindOnTheWire, PortStreamFactsOnTheWire,
};
pub use graph_wire_types::{
    GraphLinkEndOnTheWire, GraphTransactionAddedGroup, GraphTransactionAddedNode,
    GraphTransactionAddedNote, GraphTransactionConnectedLink,
    GraphTransactionInputOverriddenByALink, GraphTransactionNodeInsertedBecause,
    GraphTransactionSavedValueRetyped, GraphTransactionToolResult, InsertedNodeOnTheWire,
    RefusedGraphLinkOnTheWire,
};
pub use graphics_frames_in_flight::GraphicsFramesInFlight;
pub use link_check_wire_types::{
    ConvertNodeToInsertOnTheWire, LinkCandidateChecked, LinkCandidateEnd, LinkCandidateNotChecked,
    LinkCandidatesCheckResult, LinkCheckResult, PinLinkMarksOnTheWire, PinLinkOutcomeOnTheWire,
    PinLinkWarningOnTheWire,
};
pub use live_performance_wire_types::{
    EndOfAMeasuredWireOnTheWire, HowAMeasuredNodeRunsOnTheWire, LivePerformanceMeasuredOnTheWire,
    LivePerformanceOfOneSecondOnTheWire, MeasuredNodeOnTheWire, MeasuredNodesOnTheWire,
    MeasuredStepsAndValuesOnTheWire, MeasuredWireOnTheWire, MeasuredWiresOnTheWire,
    NameANodeGaveOnTheWire, NodesOfOneSecondOnTheWire, StepsAndValuesOfOneSecondOnTheWire,
    WireCountsOfOneSecondOnTheWire,
};
pub use log_wire_types::LogsToolResult;
pub use node_background_work::{
    BYTES_A_BACKGROUND_WORK_NAME_HOLDS, BackgroundWorkOfOneNode, BackgroundWorkReportRefused,
    NodeBackgroundWorkOnTheWire, NodeBackgroundWorkStateOnTheWire,
    PIECES_OF_BACKGROUND_WORK_ONE_NODE_SHOWS,
};
pub use node_type_wire_types::{
    DescribeNodeTypesToolResult, GraphGeneratorListed, ListNodeTypesToolResult,
    ListPinTypesToolResult, NamedPinTypeListed, NamedPinTypeReadFromSource, NodeTypeCategoryFrom,
    NodeTypeDescribedFrom, NodeTypeDescribedOrWhyNot, NodeTypeDescription, NodeTypeInputDescribed,
    NodeTypeInputMode, NodeTypeKind, NodeTypeListed, NodeTypeNotDescribed,
    NodeTypePinGroupDescribed, NodeTypePortDescribed, NodeTypePortPin, NodeTypeSourceListed,
    NodeTypeSourceListedOrigin, PinTypeConversionListed, PinTypeListed, SetNodeTypeGroupToolResult,
};
pub use node_ui_wire_types::{
    ListProjectNodeUiElementsToolResult, NodeUiControlPinType, NodeUiManifest,
    NodeUiManifestControl, NodeUiManifestNodeBody, ProjectNodeUiElement,
    ProjectNodeUiElementListed, ProjectNodeUiManifestListed, ProjectNodeUiManifestNotRead,
    ProjectNodeUiModule,
};
pub use ocio_wire_types::{
    ColorSpaceInAnOcio, DisplayInAnOcio, ListColorSpacesToolResult, LookInAnOcio,
};
pub use open_project_listing_wire_types::{
    CancelProjectActionToolResult, CaptureDeviceOnTheWire, CloseViewerToolResult,
    DescribeProjectActionToolResult, DescribeProjectActionToolResultProject,
    DisplayViewAViewerAsksFor, DisplayViewOfAViewer, ListOpenProjectsToolResult,
    ListOpenProjectsToolResultProject, ListedProjectState, OpenViewerToolResult,
    OutputPortViewerReads, ProjectActionKindOnTheWire, ProjectActionQueuedToolResult,
    ProjectActionStateOnTheWire, ProjectActionStepOnTheWire,
    ProjectActionsUnderWayResourceContents, ProjectLocationOnTheWire, ProjectVenvSyncOnTheWire,
    ProjectVenvSyncPackageKindOnTheWire, ProjectVenvSyncPackageOnTheWire,
    ProjectVenvSyncPackageStateOnTheWire, ProjectVenvSyncPhaseOnTheWire,
    SetProjectClockScaleToolResult, SetProjectTimeHeldToolResult,
};
pub use past_hour_wire_types::{
    NodeOverThePastHourOnTheWire, PointsOfThePastHourOnTheWire, ReadPastHourToolResult,
    ValueOverThePastHourOnTheWire, WireOverThePastHourOnTheWire,
};
pub use pending_change_wire_types::{
    ListPendingChangesToolResult, PendingChangeLinkOnTheWire, PendingChangeNodeOnTheWire,
    PendingChangeOnTheWire, PendingChangeValueOnTheWire,
};
pub use performance_recording_wire_types::{
    AddRecordingMarkerToolResult, CellOfARecordingQuery, ChangeRecordingLimitsToolResult,
    ChangeRecordingToolResult, DeleteRecordingToolResult, EndOfASavedRecording,
    EventsOfASavedRecording, ExportRecordingToolResult, GraphicsCardDuringARecording,
    GraphicsDeviceOfARecording, HowThreadsWereSeenOnTheirCores, ImportRecordingToolResult,
    ListRecordedRunsToolResult, ListRecordingsToolResult, LowestAndHighestReading,
    MOST_ROWS_A_RECORDING_ANSWERS, PackageOfARecording, QueryRecordingToolResult, RecordedRun,
    RecordedRunsOfANode, RecordingLimits, RecordingUnderWaySoFar, SavedRecordingOnTheWire,
    StartRecordingToolResult, StopRecordingToolResult, TotalRecordedRunsByNodeToolResult,
    WhatARecordedTickCountsOnTheWire, WhyARecordingEndedOnTheWire,
};
pub use project_beat::{
    AnchoredProjectBeat, ProjectBeat, ProjectBeatAnchor, ProjectBeatTick, ticks_passed_over_between,
};
pub use project_beat_source::{
    BeatAsAPresenterFindsIt, ProjectBeatSource, ReportPresentationToolResult,
};
pub use project_clock_spec::{DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS, ProjectClockSpec};
pub use project_code_check_wire_types::{
    ProjectCodeCheckFinding, ProjectCodeCheckKind, ProjectCodeCheckResult, ProjectCodeCheckRun,
    ProjectCodeCheckSeverity, ProjectCodeCheckState, ProjectCodeCheckVerdict, ProjectFileChecked,
};
pub use project_condition_wire_types::{
    DiagnosticKindOnTheWire, DiagnosticOnTheWire, DiagnosticPlaceOnTheWire,
    DiagnosticRecoveryOnTheWire, NodeHealthOnTheWire, ProjectConditionOnTheWire,
    ProjectHealthOnTheWire, ProjectLoadOnTheWire,
};
pub use project_wire_types::{
    AssetAudioFactsOnTheWire, AssetImageFactsOnTheWire, AssetLutFactsOnTheWire,
    AssetMediaFactsOnTheWire, AssetMediaFactsReadOnTheWire, AssetPreviewOnTheWire,
    AssetSceneFactsOnTheWire, AssetTransactionToolResult, AssetVideoFactsOnTheWire,
    ControlOperationRefusalOnTheWire, CreateNodeFileToolResult, CreateNodeUiElementToolResult,
    CreateProjectToolResult, DeleteProjectToolResult, DependencyTransactionToolResult,
    DescribeAssetToolResult, DuplicateProjectToolResult, GraphGeneratorPromotedInputReadFromSource,
    GraphGeneratorReadFromSource, ImportProjectToolResult, ListAssetsToolResult,
    ListCompsToolResult, ListDependenciesToolResult, ListProjectFilesToolResult,
    ListProjectViewsToolResult, ListSamplesToolResult, ListSamplesToolResultSample,
    ListedProjectDependencyOnTheWire, NodeModuleNotReadable, NodeNotRunningBecauseOnTheWire,
    NodeTypeOfOneProjectSource, NodeTypePortReadFromSource, NodeTypeReadFromSource,
    NodeTypeSourceOrigin, NodeTypeSourceReadWithoutRunningIt, ProjectAssetOnTheWire,
    ProjectAssetWithItsMediaFactsOnTheWire, ProjectChangeFeedEntryOnTheWire, ProjectCompOnTheWire,
    ProjectDependencyOnTheWire, ProjectFileOnTheWire, ProjectFilePlaceOnTheWire,
    ProjectFileTransactionToolResult, ProjectNodeTypesReadFromSource,
    ProjectSettingsTransactionToolResult, ProjectTransactionOnTheWire,
    ProjectTransactionRequestOnTheWire, ProjectTransactionsResourceContents,
    ProjectViewDeclaredPort, ProjectViewListed, ReadAssetPreviewToolResult,
    ReadProjectFileToolResult, RefusedProjectActionOnTheWire, RemoveProjectToolResult,
    SuggestedOperationCall, UpdateDependencyToolResult,
};
pub use recorded_graphics_work_wire_type::WorkOfAGraphicsPass;
pub use recorded_meshes_wire_types::{TotalOfARecordedMesh, TotalRecordedMeshesToolResult};
pub use recorded_shader_numbers_wire_types::{
    TotalOfARecordedShaderNumber, TotalRecordedShaderNumbersToolResult,
};
pub use recording_comparison_wire_types::{
    CompareRecordingsToolResult, ComparedInputValues, ComparedPictures, ComparedShaderBuilds,
    ComparedTimesOfRecordedBlocks, InputValueThatDiffers, PackageThatDiffers,
    PicturesOfANodeTogether, ShaderBuildsOfARecording, TimesOfRecordedBlocks,
};
pub use recording_stretch_wire_types::{
    BlockAtTheOtherEndOfMessages, BlockFoundInARecording, FindRecordedBlockToolResult,
    KindOfARecordedRow, LatePictureOfARecording, ListLatePicturesToolResult,
    ListRecordedLogLinesToolResult, MARK_OF_A_BLOCK_THAT_RAISED,
    MARK_OF_A_BLOCK_WHOSE_PROCESS_DIED, MARK_OF_A_POINT, RanAtTheSameTime, RanBeforeALatePicture,
    ReadRecordedBlockToolResult, ReadRecordingPicturesToolResult, ReadRecordingStretchToolResult,
    RecordedLogLine, RowOfARecording, TotalOfRecordedBlocks, TotalRecordedBlocksToolResult,
};
pub use runtime_health_wire_types::{
    DescribeRuntimeToolResult, LOOPBACK_HTTP_LISTENER_DEFAULT_PORT,
    MACHINE_RUNTIME_LOCK_HOLDER_ROUTE_PATH, MachineRuntimeLockHolderPidAnswer,
    TatoStudioCameraStateOnTheWire,
};
pub use video_capture_device_wire_types::{
    ListVideoCaptureDevicesToolResult, VideoCaptureDeviceOnTheWire,
};

/// The route MCP's Streamable HTTP transport is served on.
pub const MCP_STREAMABLE_HTTP_ROUTE_PATH: &str = "/mcp";

/// The request target a client upgrades to MCP's stdio framing on.
pub const MCP_STDIO_UPGRADE_REQUEST_TARGET: &str = "/mcp/stdio";

/// The `Upgrade` protocol token [`MCP_STDIO_UPGRADE_REQUEST_TARGET`] switches to, matched
/// case-insensitively.
pub const MCP_STDIO_UPGRADE_PROTOCOL_TOKEN: &str = "mcp-stdio";

/// The byte that ends a client's input on an upgraded [`MCP_STDIO_UPGRADE_REQUEST_TARGET`] stream
/// over a Windows named pipe, which cannot be closed in one direction: ASCII's end of
/// transmission, which JSON never carries unescaped.
pub const MCP_STDIO_END_OF_INPUT_BYTE_OVER_A_WINDOWS_NAMED_PIPE: u8 = 0x04;

/// The route each control operation is served on as one JSON-RPC 2.0 request per HTTP `POST`.
pub const CONTROL_JSON_RPC_ROUTE_PATH: &str = "/control";

/// The request target a client opens a WebSocket on that carries one JSON-RPC 2.0 message per
/// text frame both ways, and stays open for notifications.
pub const CONTROL_JSON_RPC_WEBSOCKET_REQUEST_TARGET: &str = "/control/ws";

/// The route prefix each control operation is served under over REST: `POST` to it followed by
/// the operation's method name, the operation's params as the JSON body.
pub const CONTROL_REST_OPERATION_ROUTE_PATH_PREFIX: &str = "/api/operations/";

/// The route the REST description of the control operations is served on, generated from the
/// control contract.
pub const CONTROL_REST_OPENAPI_DOCUMENT_ROUTE_PATH: &str = "/api/openapi.json";

/// The REST route the control operation `method_name` is served on.
pub fn control_rest_operation_route_path(method_name: &str) -> String {
    format!("{CONTROL_REST_OPERATION_ROUTE_PATH_PREFIX}{method_name}")
}

/// The header a control client names the contract version it was built against in; another
/// version than the runtime's is refused before any call is served.
pub const CONTROL_CONTRACT_VERSION_HEADER_NAME: &str = "tatolab-control-contract-version";

/// The header a control client names the contract revision it was built against in, read as 0
/// when absent; a higher revision than the runtime's is refused before any call is served.
pub const CONTROL_CONTRACT_REVISION_HEADER_NAME: &str = "tatolab-control-contract-revision";

/// The header a control client names itself in, which a change it makes with no author is
/// recorded under.
pub const CONTROL_CLIENT_NAME_HEADER_NAME: &str = "tatolab-control-client-name";

#[cfg(test)]
mod diagnostic_kind_tests;
#[cfg(test)]
mod tests;
