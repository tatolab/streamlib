// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The params each registered operation takes, and the argument types several share.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;

mod asset_and_comp_requests;
mod dependency_requests;
mod discovery_and_subscription_requests;
mod external_control_requests;
mod graph_edit_requests;
mod node_type_requests;
mod pending_change_requests;
mod performance_recording_requests;
mod project_action_requests;
mod project_file_and_view_requests;
mod project_lifecycle_requests;

pub use asset_and_comp_requests::{
    ASSET_ARGUMENT_DESCRIPTION, COMP_ASSET_ARGUMENT_DESCRIPTION,
    COMP_DISPLAY_NAME_ARGUMENT_DESCRIPTION, CreateCompRequest, DeleteAssetRequest,
    DeleteCompRequest, DescribeAssetRequest, ImportAssetRequest, ListAssetsRequest,
    ListCompsRequest, ProjectAssetKindArgument, ReadAssetPreviewRequest, RelocateAssetRequest,
    ReplaceAssetRequest, SetAssetSettingsRequest, SetCompDisplayNameRequest,
};
pub use dependency_requests::{
    AddDependencyRequest, IMPORT_SOURCE_ARGUMENT_DESCRIPTION,
    IMPORTING_PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION, ListDependenciesRequest,
    RefreshFragmentsRequest, RemoveDependencyRequest, UpdateDependencyRequest,
    UseDependencyCompRequest,
};
pub use discovery_and_subscription_requests::{
    DescribeRuntimeRequest, DiscoverRequest, GRAPH_COMP_ARGUMENT_DESCRIPTION, GraphRequest,
    ListAudioCaptureDevicesRequest, ListOpenProjectsRequest, ListVideoCaptureDevicesRequest,
    LogsRequest, ReadNodeContentsRequest, ReadPastHourRequest, ReadProjectChangesRequest,
    ReadProjectTickRequest, SubscribeFinishedPicturesRequest, SubscribeGraphChangesRequest,
    SubscribeInputValueChangesRequest, SubscribeLivePerformanceRequest,
    SubscribeProjectActionChangesRequest, SubscribeProjectChangesRequest,
    SubscribeProjectLogRecordsRequest,
};
pub use external_control_requests::{
    DEFAULT_SECONDS_A_CONTROL_IS_LEARNED_FOR, LONGEST_SECONDS_A_CONTROL_IS_LEARNED_FOR,
    LearnExternalControlRequest, ListExternalControlsRequest, RemoveExternalControlBindingRequest,
    ReportExternalControlMoveRequest, SetExternalControlBindingRequest, SetOscListeningRequest,
    SetRemoteEventsRequest,
};
pub use graph_edit_requests::{
    AddGroupRequest, AddNodeRequest, AddNoteRequest, CheckLinkCandidatesRequest, CheckLinkRequest,
    CollapseSelectionIntoSubgraphRequest, ImportGraphGeneratorRequest, LinkCandidatesAmong,
    LinkCandidatesFrom, OneLinkGraphEditRequest, OneNodeGraphEditRequest, RemoveGroupRequest,
    RemoveNoteRequest, RenameNodeRequest, SetGroupFieldsRequest, SetNodeInputValueRequest,
    SetNoteFieldsRequest, SetStudioFieldsRequest, TransactRequest, UndoOrRedoRequest,
    UnlockSubgraphRequest,
};
pub use node_type_requests::{
    DescribeNodeTypesRequest, ListNodeTypesRequest, ListPinTypesRequest, SetNodeTypeGroupRequest,
};
pub use pending_change_requests::{
    AcceptOrUndoChangeRequest, ChangeValueArgument, DuplicateProjectBeforeChangeRequest,
    PutBackChangeValuesRequest,
};
pub use performance_recording_requests::{
    AddRecordingMarkerRequest, ChangeRecordingLimitsRequest, ChangeRecordingRequest,
    CompareRecordingsRequest, DeleteRecordingRequest, ExportRecordingRequest,
    FindRecordedBlockRequest, ImportRecordingRequest, ListLatePicturesRequest,
    ListRecordedLogLinesRequest, ListRecordedRunsRequest, ListRecordingsRequest,
    QueryRecordingRequest, ReadRecordedBlockRequest, ReadRecordingPicturesRequest,
    ReadRecordingStretchRequest, StartRecordingRequest, StopRecordingRequest,
    SubscribeRecordingChangesRequest, TotalRecordedBlocksRequest, TotalRecordedMeshesRequest,
    TotalRecordedRunsByNodeRequest, TotalRecordedShaderNumbersRequest,
};
pub use project_action_requests::{
    OneProjectActionRequest, PROJECT_ACTION_ARGUMENT_DESCRIPTION,
    PROJECT_ACTION_PROJECT_ARGUMENT_DESCRIPTION, ReportPresentationRequest,
    SetProjectClockScaleRequest, SetProjectTimeHeldRequest,
};
pub use project_file_and_view_requests::{
    CheckProjectCodeRequest, CloseViewerRequest, CreateNodeFileRequest, CreateNodeUiElementRequest,
    DisplayViewAViewerAsksFor, ListProjectFilesRequest, ListProjectNodeUiElementsRequest,
    ListProjectViewsRequest, NewNodeFileStartingPoint, OpenViewerRequest,
    PROJECT_FILE_PATH_ARGUMENT_DESCRIPTION, PROJECT_ID_ARGUMENT_DESCRIPTION,
    ReadProjectFileRequest, WriteProjectFileRequest,
};
pub use project_lifecycle_requests::{
    CreateProjectRequest, DuplicateProjectRequest, ImportProjectRequest, ListSamplesRequest,
    OpenOrReloadProjectRequest, RenameProjectRequest, SetProjectCoverRequest,
    SetProjectDescriptionRequest, SetProjectOcioRequest,
};

/// What a graph edit's `mode` argument says.
pub const GRAPH_EDIT_MODE_ARGUMENT_DESCRIPTION: &str = "`commit`, the default: the edit is applied to the running project, written to the comp's graph document and recorded as one commit on the project's history, so it is kept on the next load and undo reverses it. `live`: applied to the running project alone, never in history, and gone on the next load, except a value set live on a `kept` input, which is held across the project's close and the next load while a `reset` input forgets its one when the project is opened anew. Send a continuous gesture as one transaction when it ends.";

/// What a change's `author` argument says.
pub const AUTHOR_ARGUMENT_DESCRIPTION: &str = "Who the change is by, as history records it and undo follows it, and in `request` what it is made for, so an agent's several edits for one request are held as one change. Omit it to be the agent the MCP client named in its `clientInfo`.";

/// What a change's `idempotency_key` argument says.
pub const IDEMPOTENCY_KEY_ARGUMENT_DESCRIPTION: &str = "A key the caller mints once per user gesture, such as a slider drag committed on release. Sent again under a key the project's history holds, the action applies nothing and answers the transaction the key first applied. Omit it to apply the action each time it is sent. A `live` edit is never recorded, so its key is not kept.";

/// What `project_directory` says where it names the project an operation acts on.
pub const PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION: &str = "The project, by absolute path: a folder holding `tatolab-project.json` and its comp assets' graph documents.";

/// What `asset_project_directory` says.
pub const ASSET_PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION: &str =
    "The project, by absolute path: a folder holding `tatolab-project.json`.";

/// Whether a graph edit is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphEditMode {
    /// Applied, written to the graph document and recorded in history.
    #[default]
    Commit,
    /// Applied to the running project alone.
    Live,
}

impl GraphEditMode {
    /// The mode as the wire spells it.
    pub fn on_the_wire(self) -> &'static str {
        match self {
            Self::Commit => "commit",
            Self::Live => "live",
        }
    }
}

/// Who a change is by, as a caller names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectTransactionAuthorKindArgument {
    /// A person, through the studio or the CLI.
    Person,
    /// An agent.
    Agent,
}

/// A change's author as a caller names it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectTransactionAuthorArgument {
    /// Whether a person or an agent made the change.
    #[schemars(description = "`person` or `agent`.")]
    pub kind: ProjectTransactionAuthorKindArgument,
    /// The author's name.
    #[schemars(
        description = "The author's name as history shows it. Omit it for the name the client gave itself."
    )]
    pub name: Option<String>,
    /// The request the change is made for.
    #[schemars(
        description = "What the person asked for, when the change is one of several made for it. Every change naming the same `id` is held as one pending change, whichever operation made it: `list_pending_changes` answers what they come to, and a person accepts it, undoes it in one step, or puts single values back."
    )]
    pub request: Option<ProjectTransactionRequestArgument>,
}

/// The request a change is made for, as a caller names it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectTransactionRequestArgument {
    /// The request's id.
    #[schemars(
        description = "An id the caller mints once per request, such as a UUID, and sends with every change it makes for it."
    )]
    pub id: String,
    /// The request.
    #[schemars(description = "The request, in the person's own words.")]
    pub text: String,
}

/// The params of an operation on one project, named by its directory.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OneProjectByItsDirectoryRequest {
    /// The project's directory.
    #[schemars(description = PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION)]
    pub project_directory: PathBuf,
}
