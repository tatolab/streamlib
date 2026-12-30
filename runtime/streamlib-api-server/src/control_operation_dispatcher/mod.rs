// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one dispatcher every adapter calls: it runs a registered operation against the runtime
//! and answers its result or its refusal, holding no adapter's wire shape.

use std::path::PathBuf;
use std::sync::{Arc, Weak};

use serde::Serialize;
use serde_json::Value;
use streamlib::sdk::runtime::{OperationsOnTheProjectsLoadedInThisRuntime, ProjectActionQueued};
use streamlib_control_contract::{
    ControlContractVersionMismatch, ControlOperationCall, DescribeRuntimeRequest, DiscoverRequest,
    DiscoverResult, GraphEditMode, GraphRequest, ListAudioCaptureDevicesRequest,
    ListOpenProjectsRequest, ListVideoCaptureDevicesRequest, OneProjectByItsDirectoryRequest,
    ProjectTransactionAuthorArgument, ProjectTransactionAuthorKindArgument,
    ProjectTransactionRequestArgument, SubscribeGraphChangesRequest, SubscribeGraphChangesResult,
    SubscribeInputValueChangesRequest, SubscribeInputValueChangesResult,
    SubscribeProjectActionChangesRequest, SubscribeProjectActionChangesResult,
    SubscribeProjectChangesRequest, SubscribeProjectChangesResult,
    SubscribeProjectLogRecordsRequest, SubscribeProjectLogRecordsResult,
};
use streamlib_project_repository::{
    CompGraphAction, GraphEditComp, ProjectRepositoriesOpenInThisRuntime, ProjectRepository,
    ProjectRepositoryRefusal, ProjectTransactionAuthor, ProjectTransactionAuthorKind,
    ProjectTransactionRequest,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    AssetTransactionToolResult, CancelProjectActionToolResult, CloseViewerToolResult,
    ControlOperationRefusalCode, ControlOperationRefusalOnTheWire, CreateNodeFileToolResult,
    CreateNodeUiElementToolResult, CreateProjectToolResult, DeleteProjectToolResult,
    DependencyTransactionToolResult, DescribeAssetToolResult, DescribeNodeTypesToolResult,
    DescribeProjectActionToolResult, DescribeRuntimeToolResult, DuplicateProjectToolResult,
    GraphTransactionToolResult, ImportProjectToolResult, LinkCandidatesCheckResult,
    LinkCheckResult, ListAssetsToolResult, ListAudioCaptureDevicesToolResult,
    ListColorSpacesToolResult, ListCompsToolResult, ListDependenciesToolResult,
    ListNodeTypesToolResult, ListOpenProjectsToolResult, ListPendingChangesToolResult,
    ListPinTypesToolResult, ListProjectFilesToolResult, ListProjectNodeUiElementsToolResult,
    ListProjectViewsToolResult, ListSamplesToolResult, ListVideoCaptureDevicesToolResult,
    LogsToolResult, OpenViewerToolResult, ProjectActionQueuedToolResult, ProjectCodeCheckResult,
    ProjectFileTransactionToolResult, ProjectSettingsTransactionToolResult,
    ProjectTransactionOnTheWire, ProjectTransactionsResourceContents, ReadAssetPreviewToolResult,
    ReadProjectFileToolResult, RemoveProjectToolResult, ReportPresentationToolResult,
    SetNodeTypeGroupToolResult, SetProjectClockScaleToolResult, SetProjectTimeHeldToolResult,
    StartRecordingToolResult, StopRecordingToolResult, UpdateDependencyToolResult,
};

use crate::asset_media_facts_reads::AssetMediaFactsReadsInThisRuntime;
use crate::comp_graph_transaction_executor::{
    CompGraphTransactionExecutor, GraphTransactionRefusal,
};
use crate::control_operations_on_loaded_projects::ViewersOneConnectionHoldsOpen;
use crate::control_operations_on_project_assets::the_idempotency_key_a_caller_sent;
use crate::control_subscriptions_of_one_connection::ControlSubscriptionsOfOneConnection;
use crate::mcp_project_change_feed::{
    ProjectActionTheRuntimeRefused, ProjectActionsRefusedSinceTheRuntimeStarted,
};
use crate::project_node_types_followed_for_changes::ProjectNodeTypesLastListed;
use crate::refusal_code_and_place::RefusalCodeAndPlace;

mod contract_a_client_names;
mod discovery_and_subscription_operation_answers;
mod graph_edit_operation_answers;
mod project_action_operation_answers;
mod project_lifecycle_operation_answers;
mod project_listing_on_the_wire;

use project_listing_on_the_wire::capture_device_on_the_wire;
pub(crate) use project_listing_on_the_wire::{
    listed_project_state_on_the_wire, project_action_step_on_the_wire, project_location_on_the_wire,
};

pub(crate) use contract_a_client_names::ContractAClientNames;

use discovery_and_subscription_operation_answers::subscribe_to_project_log_records;

/// The author a change by an unnamed client is recorded under.
const AUTHOR_NAME_OF_AN_UNNAMED_CLIENT: &str = "an MCP client";

/// Where a control request came from, as the runtime saw it arrive.
#[derive(Clone, Debug)]
pub(crate) struct ControlRequestOrigin {
    /// The name the client gave itself, if it gave one.
    pub(crate) client_name: Option<String>,
    /// The subscriptions of the connection it arrived on, when that connection stays open to be
    /// sent notifications.
    pub(crate) subscriptions: Option<Arc<ControlSubscriptionsOfOneConnection>>,
    /// The viewers the connection it arrived on holds open, when that connection stays open.
    pub(crate) viewers_held_open: Option<Arc<ViewersOneConnectionHoldsOpen>>,
}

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

/// Why a registered operation answered no result.
#[derive(Debug)]
pub(crate) enum ControlOperationRefusal {
    /// The runtime refused the action, naming what it refused in its own words.
    RefusedAction(Box<ControlOperationRefusalOnTheWire>),
    /// The operation was not carried out, for a reason its code and place name, in the
    /// runtime's own words.
    Coded {
        code_and_place: Box<RefusalCodeAndPlace>,
        why: String,
    },
    /// The client was built against another contract version than the runtime serves.
    ContractVersionMismatch(ControlContractVersionMismatch),
}

impl ControlOperationRefusal {
    /// This refusal of `action` as every door carries it.
    pub(crate) fn into_the_refusal_on_the_wire(
        self,
        action: &str,
    ) -> ControlOperationRefusalOnTheWire {
        match self {
            Self::RefusedAction(refused) => *refused,
            Self::Coded {
                code_and_place,
                why,
            } => code_and_place.on_the_refusal_of(action, why),
            Self::ContractVersionMismatch(mismatch) => {
                ControlOperationRefusalOnTheWire::of_the_action(
                    action,
                    ControlOperationRefusalCode::Refused,
                    format!("{action} failed: {mismatch}"),
                )
            }
        }
    }

    /// This refusal, of the same kind, its words led by `context`.
    pub(crate) fn with_its_words_after(self, context: impl std::fmt::Display) -> Self {
        match self {
            Self::Coded {
                code_and_place,
                why,
            } => Self::Coded {
                code_and_place,
                why: format!("{context}: {why}"),
            },
            Self::RefusedAction(mut refused) => {
                refused.runtime_words = format!("{context}: {}", refused.runtime_words);
                Self::RefusedAction(refused)
            }
            Self::ContractVersionMismatch(mismatch) => Self::ContractVersionMismatch(mismatch),
        }
    }

    /// The refusal of an operation understood and not carried out, coded `refused`, in the
    /// runtime's words `why`.
    pub(crate) fn failed(why: impl Into<String>) -> Self {
        Self::coded(
            RefusalCodeAndPlace::coded(ControlOperationRefusalCode::Refused),
            why.into(),
        )
    }

    /// The refusal of an operation the runtime could not carry out through no doing of the
    /// caller, coded `runtime_failed`, in its words `why`.
    pub(crate) fn runtime_failed(why: impl Into<String>) -> Self {
        Self::coded(
            RefusalCodeAndPlace::coded(ControlOperationRefusalCode::RuntimeFailed),
            why.into(),
        )
    }

    /// A refusal coded and placed by `code_and_place`, in the runtime's words `why`.
    pub(crate) fn coded(code_and_place: RefusalCodeAndPlace, why: String) -> Self {
        Self::Coded {
            code_and_place: Box::new(code_and_place),
            why,
        }
    }

    /// The refusal of `method_name` for the project repository's `refusal`, with its code and
    /// place.
    pub(crate) fn of_a_project_repository_refusal(
        method_name: &str,
        refusal: &ProjectRepositoryRefusal,
    ) -> Self {
        Self::coded(
            RefusalCodeAndPlace::of_a_project_repository_refusal(refusal),
            format!("{method_name} failed: {refusal}"),
        )
    }

    /// The refusal of `method_name` for the engine's `refusal`, with its code and place.
    pub(crate) fn of_an_engine_error(
        method_name: &str,
        refusal: &streamlib::sdk::error::Error,
    ) -> Self {
        Self::coded(
            RefusalCodeAndPlace::of_an_engine_error(refusal),
            format!("{method_name} failed: {refusal}"),
        )
    }

    /// The refusal of a task handed off the async runtime that did not finish, `task` naming it,
    /// as in `"logs failed: the read"`.
    pub(crate) fn the_task_did_not_finish(
        task: impl std::fmt::Display,
    ) -> impl FnOnce(tokio::task::JoinError) -> Self {
        move |join_failure| Self::runtime_failed(format!("{task} did not finish: {join_failure}"))
    }
}

impl std::fmt::Display for ControlOperationRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RefusedAction(refused) => {
                write!(
                    formatter,
                    "{} failed: {}",
                    refused.action, refused.runtime_words
                )
            }
            Self::Coded { why, .. } => formatter.write_str(why),
            Self::ContractVersionMismatch(mismatch) => mismatch.fmt(formatter),
        }
    }
}

impl From<String> for ControlOperationRefusal {
    fn from(why_in_the_runtime_words: String) -> Self {
        Self::failed(why_in_the_runtime_words)
    }
}

impl From<ProjectRepositoryRefusal> for ControlOperationRefusal {
    /// The project repository's `refusal`, coded and placed, in its own words alone.
    fn from(refusal: ProjectRepositoryRefusal) -> Self {
        Self::coded(
            RefusalCodeAndPlace::of_a_project_repository_refusal(&refusal),
            refusal.to_string(),
        )
    }
}

/// The runtime's services every operation reaches.
#[derive(Clone)]
pub(crate) struct ControlOperationDispatcher {
    pub(crate) operations_on_the_loaded_projects:
        Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    pub(crate) project_repositories: Arc<ProjectRepositoriesOpenInThisRuntime>,
    pub(crate) project_actions_refused: Arc<ProjectActionsRefusedSinceTheRuntimeStarted>,
    pub(crate) asset_media_facts_reads: Arc<AssetMediaFactsReadsInThisRuntime>,
    pub(crate) project_node_types_last_listed: Arc<ProjectNodeTypesLastListed>,
}

/// A dispatcher's services held without keeping any of them alive, for a task that outlives no
/// handler.
#[derive(Clone)]
pub(crate) struct ControlOperationDispatcherHeldWeakly {
    operations_on_the_loaded_projects: Weak<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    project_repositories: Weak<ProjectRepositoriesOpenInThisRuntime>,
    project_actions_refused: Weak<ProjectActionsRefusedSinceTheRuntimeStarted>,
    asset_media_facts_reads: Weak<AssetMediaFactsReadsInThisRuntime>,
    project_node_types_last_listed: Weak<ProjectNodeTypesLastListed>,
}

impl ControlOperationDispatcherHeldWeakly {
    /// The dispatcher again, while every one of its services is still alive.
    pub(crate) fn upgrade(&self) -> Option<ControlOperationDispatcher> {
        Some(ControlOperationDispatcher {
            operations_on_the_loaded_projects: self.operations_on_the_loaded_projects.upgrade()?,
            project_repositories: self.project_repositories.upgrade()?,
            project_actions_refused: self.project_actions_refused.upgrade()?,
            asset_media_facts_reads: self.asset_media_facts_reads.upgrade()?,
            project_node_types_last_listed: self.project_node_types_last_listed.upgrade()?,
        })
    }
}

impl ControlOperationDispatcher {
    /// This dispatcher, held without keeping its services alive.
    pub(crate) fn held_weakly(&self) -> ControlOperationDispatcherHeldWeakly {
        ControlOperationDispatcherHeldWeakly {
            operations_on_the_loaded_projects: Arc::downgrade(
                &self.operations_on_the_loaded_projects,
            ),
            project_repositories: Arc::downgrade(&self.project_repositories),
            project_actions_refused: Arc::downgrade(&self.project_actions_refused),
            asset_media_facts_reads: Arc::downgrade(&self.asset_media_facts_reads),
            project_node_types_last_listed: Arc::downgrade(&self.project_node_types_last_listed),
        }
    }

    /// Run `call` for a request from `request_origin`.
    pub(crate) async fn dispatch(
        &self,
        call: ControlOperationCall,
        request_origin: &ControlRequestOrigin,
    ) -> Result<ControlOperationAnswer, ControlOperationRefusal> {
        match call {
            ControlOperationCall::Discover(DiscoverRequest {
                contract_version,
                contract_revision,
            }) => self
                .discover(ContractAClientNames::named(
                    contract_version,
                    contract_revision,
                ))
                .map(ControlOperationAnswer::Discover),
            ControlOperationCall::SubscribeProjectChanges(SubscribeProjectChangesRequest {
                projects,
            }) => self
                .subscribe_to_project_changes(projects, request_origin)
                .map(ControlOperationAnswer::SubscribeProjectChanges),
            ControlOperationCall::SubscribeProjectLogRecords(
                SubscribeProjectLogRecordsRequest {
                    project_directories,
                },
            ) => subscribe_to_project_log_records(project_directories, request_origin)
                .map(ControlOperationAnswer::SubscribeProjectLogRecords),
            ControlOperationCall::SubscribeGraphChanges(SubscribeGraphChangesRequest {
                projects: loaded_projects,
            }) => self
                .subscribe_to_comp_graph_changes(loaded_projects, request_origin)
                .await
                .map(ControlOperationAnswer::SubscribeGraphChanges),
            ControlOperationCall::SubscribeInputValueChanges(
                SubscribeInputValueChangesRequest {
                    projects: loaded_projects,
                },
            ) => self
                .subscribe_to_input_value_changes(loaded_projects, request_origin)
                .await
                .map(ControlOperationAnswer::SubscribeInputValueChanges),
            ControlOperationCall::SubscribeProjectActionChanges(
                SubscribeProjectActionChangesRequest {},
            ) => self
                .subscribe_to_project_action_changes(request_origin)
                .await
                .map(ControlOperationAnswer::SubscribeProjectActionChanges),
            ControlOperationCall::DescribeRuntime(DescribeRuntimeRequest {}) => {
                Ok(ControlOperationAnswer::DescribeRuntime(
                    self.operations_on_the_loaded_projects
                        .describe_this_runtime(),
                ))
            }
            ControlOperationCall::ListAudioCaptureDevices(ListAudioCaptureDevicesRequest {}) => {
                self.list_audio_capture_devices()
                    .await
                    .map(ControlOperationAnswer::ListAudioCaptureDevices)
            }
            ControlOperationCall::ListVideoCaptureDevices(ListVideoCaptureDevicesRequest {}) => {
                self.list_video_capture_devices()
                    .await
                    .map(ControlOperationAnswer::ListVideoCaptureDevices)
            }
            ControlOperationCall::StartRecording(request) => self
                .start_recording(request)
                .await
                .map(ControlOperationAnswer::StartRecording),
            ControlOperationCall::StopRecording(request) => self
                .stop_recording(request)
                .await
                .map(ControlOperationAnswer::StopRecording),
            ControlOperationCall::ListOpenProjects(ListOpenProjectsRequest {}) => self
                .list_open_projects()
                .await
                .map(ControlOperationAnswer::ListOpenProjects),
            ControlOperationCall::Graph(GraphRequest {
                comp: loaded_project,
            }) => self
                .graph(loaded_project)
                .await
                .map(ControlOperationAnswer::Graph),
            ControlOperationCall::Transact(request) => {
                self.answer_transact(request, request_origin).await
            }
            ControlOperationCall::AddNode(request) => {
                self.answer_add_node(request, request_origin).await
            }
            ControlOperationCall::Connect(request) => {
                self.answer_connect(request, request_origin).await
            }
            ControlOperationCall::CheckLink(request) => self
                .check_link(request)
                .await
                .map(ControlOperationAnswer::CheckLink),
            ControlOperationCall::CheckLinkCandidates(request) => self
                .check_link_candidates(request)
                .await
                .map(ControlOperationAnswer::CheckLinkCandidates),
            ControlOperationCall::ImportGraphGenerator(request) => {
                self.answer_import_graph_generator(request, request_origin)
                    .await
            }
            ControlOperationCall::RemoveNode(request) => {
                self.answer_remove_node(request, request_origin).await
            }
            ControlOperationCall::Disconnect(request) => {
                self.answer_disconnect(request, request_origin).await
            }
            ControlOperationCall::SetNodeInputValue(request) => {
                self.answer_set_node_input_value(request, request_origin)
                    .await
            }
            ControlOperationCall::RenameNode(request) => {
                self.answer_rename_node(request, request_origin).await
            }
            ControlOperationCall::SetStudioFields(request) => {
                self.answer_set_studio_fields(request, request_origin).await
            }
            ControlOperationCall::AddGroup(request) => {
                self.answer_add_group(request, request_origin).await
            }
            ControlOperationCall::SetGroupFields(request) => {
                self.answer_set_group_fields(request, request_origin).await
            }
            ControlOperationCall::CollapseSelectionIntoSubgraph(request) => {
                self.answer_collapse_selection_into_subgraph(request, request_origin)
                    .await
            }
            ControlOperationCall::UnlockSubgraph(request) => {
                self.answer_unlock_subgraph(request, request_origin).await
            }
            ControlOperationCall::AddNote(request) => {
                self.answer_add_note(request, request_origin).await
            }
            ControlOperationCall::SetNoteFields(request) => {
                self.answer_set_note_fields(request, request_origin).await
            }
            ControlOperationCall::RemoveNote(request) => {
                self.answer_remove_note(request, request_origin).await
            }
            ControlOperationCall::RemoveGroup(request) => {
                self.answer_remove_group(request, request_origin).await
            }
            ControlOperationCall::OpenProject(request) => self.answer_open_project(request).await,
            ControlOperationCall::ReloadProject(request) => {
                self.answer_reload_project(request).await
            }
            ControlOperationCall::CloseProject(request) => self.answer_close_project(request).await,
            ControlOperationCall::RemoveProject(request) => {
                self.answer_remove_project(request).await
            }
            ControlOperationCall::DescribeProjectAction(request) => {
                self.answer_describe_project_action(request).await
            }
            ControlOperationCall::CancelProjectAction(request) => {
                self.answer_cancel_project_action(request).await
            }
            ControlOperationCall::RenameProject(request) => self
                .rename_project(request, request_origin)
                .await
                .map(ControlOperationAnswer::ProjectSettingsTransaction),
            ControlOperationCall::SetProjectDescription(request) => self
                .set_project_description(request, request_origin)
                .await
                .map(ControlOperationAnswer::ProjectSettingsTransaction),
            ControlOperationCall::SetProjectCover(request) => self
                .set_project_cover(request, request_origin)
                .await
                .map(ControlOperationAnswer::ProjectSettingsTransaction),
            ControlOperationCall::SetProjectOcio(request) => self
                .set_project_ocio(request, request_origin)
                .await
                .map(ControlOperationAnswer::ProjectSettingsTransaction),
            ControlOperationCall::ListColorSpaces(request) => self
                .list_color_spaces(request)
                .await
                .map(ControlOperationAnswer::ListColorSpaces),
            ControlOperationCall::DuplicateProject(request) => self
                .duplicate_project(request, request_origin)
                .await
                .map(ControlOperationAnswer::DuplicateProject),
            ControlOperationCall::DeleteProject(request) => self
                .delete_project(request)
                .await
                .map(ControlOperationAnswer::DeleteProject),
            ControlOperationCall::ListAssets(request) => self
                .list_assets(request)
                .await
                .map(ControlOperationAnswer::ListAssets),
            ControlOperationCall::ListComps(request) => self
                .list_comps(request)
                .await
                .map(ControlOperationAnswer::ListComps),
            ControlOperationCall::ReadProjectChanges(OneProjectByItsDirectoryRequest {
                project_directory,
            }) => self
                .read_project_changes(project_directory)
                .await
                .map(ControlOperationAnswer::ReadProjectChanges),
            ControlOperationCall::DescribeAsset(request) => self
                .describe_asset(request)
                .await
                .map(ControlOperationAnswer::DescribeAsset),
            ControlOperationCall::ReadAssetPreview(request) => self
                .read_asset_preview(request)
                .await
                .map(ControlOperationAnswer::ReadAssetPreview),
            ControlOperationCall::ImportAsset(request) => self
                .import_asset(request, request_origin)
                .await
                .map(ControlOperationAnswer::AssetTransaction),
            ControlOperationCall::RelocateAsset(request) => self
                .relocate_asset(request, request_origin)
                .await
                .map(ControlOperationAnswer::AssetTransaction),
            ControlOperationCall::DeleteAsset(request) => self
                .delete_asset(request, request_origin)
                .await
                .map(ControlOperationAnswer::AssetTransaction),
            ControlOperationCall::SetAssetSettings(request) => self
                .set_asset_settings(request, request_origin)
                .await
                .map(ControlOperationAnswer::AssetTransaction),
            ControlOperationCall::ReplaceAsset(request) => self
                .replace_asset(request, request_origin)
                .await
                .map(ControlOperationAnswer::AssetTransaction),
            ControlOperationCall::CreateComp(request) => self
                .create_comp(request, request_origin)
                .await
                .map(ControlOperationAnswer::AssetTransaction),
            ControlOperationCall::DeleteComp(request) => self
                .delete_comp(request, request_origin)
                .await
                .map(ControlOperationAnswer::AssetTransaction),
            ControlOperationCall::SetCompDisplayName(request) => self
                .set_comp_display_name(request, request_origin)
                .await
                .map(ControlOperationAnswer::AssetTransaction),
            ControlOperationCall::AddDependency(request) => self
                .add_dependency(request, request_origin)
                .await
                .map(ControlOperationAnswer::DependencyTransaction),
            ControlOperationCall::UpdateDependency(request) => self
                .update_dependency(request, request_origin)
                .await
                .map(ControlOperationAnswer::UpdateDependency),
            ControlOperationCall::ListDependencies(request) => self
                .list_dependencies(request)
                .await
                .map(ControlOperationAnswer::ListDependencies),
            ControlOperationCall::RemoveDependency(request) => self
                .remove_dependency(request, request_origin)
                .await
                .map(ControlOperationAnswer::DependencyTransaction),
            ControlOperationCall::UseDependencyComp(request) => self
                .use_dependency_comp(request, request_origin)
                .await
                .map(ControlOperationAnswer::GraphTransaction),
            ControlOperationCall::ListProjectFiles(request) => self
                .list_project_files(request)
                .await
                .map(ControlOperationAnswer::ListProjectFiles),
            ControlOperationCall::ReadProjectFile(request) => self
                .read_project_file(request)
                .await
                .map(ControlOperationAnswer::ReadProjectFile),
            ControlOperationCall::CreateNodeFile(request) => self
                .create_node_file(request, request_origin)
                .await
                .map(ControlOperationAnswer::CreateNodeFile),
            ControlOperationCall::CreateNodeUiElement(request) => self
                .create_node_ui_element(request, request_origin)
                .await
                .map(ControlOperationAnswer::CreateNodeUiElement),
            ControlOperationCall::WriteProjectFile(request) => self
                .write_project_file(request, request_origin)
                .await
                .map(ControlOperationAnswer::ProjectFileTransaction),
            ControlOperationCall::CheckProjectCode(request) => self
                .check_project_code(request)
                .await
                .map(ControlOperationAnswer::CheckProjectCode),
            ControlOperationCall::ListPinTypes(request) => self
                .list_pin_types(request)
                .await
                .map(ControlOperationAnswer::ListPinTypes),
            ControlOperationCall::ListNodeTypes(request) => self
                .list_node_types(request)
                .await
                .map(ControlOperationAnswer::ListNodeTypes),
            ControlOperationCall::DescribeNodeTypes(request) => self
                .describe_node_types(request)
                .await
                .map(ControlOperationAnswer::DescribeNodeTypes),
            ControlOperationCall::SetNodeTypeGroup(request) => self
                .set_node_type_group(request, request_origin)
                .await
                .map(ControlOperationAnswer::SetNodeTypeGroup),
            ControlOperationCall::ListProjectViews(request) => self
                .list_project_views(request)
                .await
                .map(ControlOperationAnswer::ListProjectViews),
            ControlOperationCall::ListProjectNodeUiElements(request) => self
                .list_project_node_ui_elements(request)
                .await
                .map(ControlOperationAnswer::ListProjectNodeUiElements),
            ControlOperationCall::ImportProject(request) => self
                .import_project(request, request_origin)
                .await
                .map(ControlOperationAnswer::ImportProject),
            ControlOperationCall::Logs(request) => {
                self.logs(request).await.map(ControlOperationAnswer::Logs)
            }
            ControlOperationCall::OpenViewer(request) => self
                .open_viewer(request, request_origin)
                .await
                .map(ControlOperationAnswer::OpenViewer),
            ControlOperationCall::CloseViewer(request) => self
                .close_viewer(request, request_origin)
                .await
                .map(ControlOperationAnswer::CloseViewer),
            ControlOperationCall::SetProjectClockScale(request) => self
                .set_project_clock_scale(request)
                .await
                .map(ControlOperationAnswer::SetProjectClockScale),
            ControlOperationCall::SetProjectTimeHeld(request) => self
                .set_project_time_held(request)
                .await
                .map(ControlOperationAnswer::SetProjectTimeHeld),
            ControlOperationCall::ReportPresentation(request) => self
                .report_presentation(request)
                .await
                .map(ControlOperationAnswer::ReportPresentation),
            ControlOperationCall::CreateProject(request) => self
                .create_project(request)
                .await
                .map(ControlOperationAnswer::CreateProject),
            ControlOperationCall::ListSamples(request) => self
                .list_samples(request)
                .await
                .map(ControlOperationAnswer::ListSamples),
            ControlOperationCall::RefreshFragments(request) => self
                .refresh_fragments(request, request_origin)
                .await
                .map(ControlOperationAnswer::GraphTransaction),
            ControlOperationCall::Undo(request) => self
                .undo(request, request_origin)
                .await
                .map(ControlOperationAnswer::ProjectTransaction),
            ControlOperationCall::Redo(request) => self
                .redo(request, request_origin)
                .await
                .map(ControlOperationAnswer::ProjectTransaction),
            ControlOperationCall::ListPendingChanges(request) => self
                .list_pending_changes(request)
                .await
                .map(ControlOperationAnswer::ListPendingChanges),
            ControlOperationCall::AcceptChange(request) => self
                .accept_change(request, request_origin)
                .await
                .map(ControlOperationAnswer::ProjectTransaction),
            ControlOperationCall::UndoChange(request) => self
                .undo_change(request, request_origin)
                .await
                .map(ControlOperationAnswer::ProjectTransaction),
            ControlOperationCall::PutBackChangeValues(request) => self
                .put_back_change_values(request, request_origin)
                .await
                .map(ControlOperationAnswer::ProjectTransaction),
            ControlOperationCall::DuplicateProjectBeforeChange(request) => self
                .duplicate_project_before_change(request, request_origin)
                .await
                .map(ControlOperationAnswer::DuplicateProject),
        }
    }

    /// Run `call` on the project at `project_directory`, its one writer held, on a blocking task;
    /// a refusal is the runtime's own words.
    pub(crate) async fn a_project_repository_call_off_the_async_runtime<
        ProjectRepositoryCallOutcome,
    >(
        &self,
        method_name: &'static str,
        project_directory: PathBuf,
        call: impl FnOnce(
            &mut ProjectRepository,
        ) -> Result<ProjectRepositoryCallOutcome, ProjectRepositoryRefusal>
        + Send
        + 'static,
    ) -> Result<ProjectRepositoryCallOutcome, ControlOperationRefusal>
    where
        ProjectRepositoryCallOutcome: Send + 'static,
    {
        let project_repositories = Arc::clone(&self.project_repositories);
        tokio::task::spawn_blocking(move || {
            let project_repository =
                project_repositories.the_project_repository_at(&project_directory)?;
            let mut project_repository = project_repository.lock();
            call(&mut project_repository)
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(format!(
            "{method_name} failed: the call"
        )))?
        .map_err(|refusal| {
            ControlOperationRefusal::of_a_project_repository_refusal(method_name, &refusal)
        })
    }

    /// The operations on the project `method_name`'s call names, or the refusal naming the loaded
    /// projects.
    pub(crate) fn the_comp_a_call_names(
        &self,
        method_name: &str,
        loaded_project: &str,
    ) -> Result<Arc<dyn streamlib::sdk::runtime::RuntimeOperations>, ControlOperationRefusal> {
        self.operations_on_the_loaded_projects
            .runtime_operations_of_the_project_a_call_names(loaded_project)
            .map_err(|refusal| ControlOperationRefusal::of_an_engine_error(method_name, &refusal))
    }

    /// Run the blocking project action `action` over the runtime's comps on a blocking task; a
    /// refusal is the engine's own words.
    pub(crate) async fn a_project_action_off_the_async_runtime<
        ProjectActionOutcome: Send + 'static,
    >(
        &self,
        action: impl FnOnce(
            &dyn OperationsOnTheProjectsLoadedInThisRuntime,
        ) -> streamlib::sdk::error::Result<ProjectActionOutcome>
        + Send
        + 'static,
    ) -> Result<ProjectActionOutcome, ControlOperationRefusal> {
        let operations_on_the_loaded_projects = Arc::clone(&self.operations_on_the_loaded_projects);
        tokio::task::spawn_blocking(move || action(operations_on_the_loaded_projects.as_ref()))
            .await
            .map_err(ControlOperationRefusal::the_task_did_not_finish(
                "the project action",
            ))?
            .map_err(|refusal| {
                ControlOperationRefusal::coded(
                    RefusalCodeAndPlace::of_an_engine_error(&refusal),
                    refusal.to_string(),
                )
            })
    }

    async fn a_project_action_queued_by(
        &self,
        project_directory: PathBuf,
        queue_the_action: impl FnOnce(
            &dyn OperationsOnTheProjectsLoadedInThisRuntime,
            PathBuf,
        ) -> streamlib::sdk::error::Result<ProjectActionQueued>
        + Send
        + 'static,
    ) -> Result<ProjectActionQueued, ControlOperationRefusal> {
        refuse_a_relative_project_directory(&project_directory)
            .map_err(ControlOperationRefusal::failed)?;
        self.a_project_action_off_the_async_runtime(move |operations_on_the_loaded_projects| {
            queue_the_action(operations_on_the_loaded_projects, project_directory)
        })
        .await
    }

    /// Apply `operations` as one transaction, its refusal kept on the project's change feed
    /// under the action `action_name`.
    pub(crate) async fn apply_a_graph_transaction(
        &self,
        action_name: &'static str,
        operations: Vec<CompGraphAction<GraphEditComp>>,
        mode: Option<GraphEditMode>,
        author: Option<ProjectTransactionAuthorArgument>,
        idempotency_key: Option<String>,
        request_origin: &ControlRequestOrigin,
    ) -> Result<GraphTransactionToolResult, ControlOperationRefusal> {
        let author = the_author_of_a_change(author, request_origin);
        let mode = mode.unwrap_or_default();
        let operations_on_the_loaded_projects = Arc::clone(&self.operations_on_the_loaded_projects);
        let project_repositories = Arc::clone(&self.project_repositories);
        let project_actions_refused = Arc::clone(&self.project_actions_refused);
        let async_runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let executor = CompGraphTransactionExecutor {
                operations_on_the_loaded_projects: operations_on_the_loaded_projects.as_ref(),
                project_repositories: &project_repositories,
                async_runtime: &async_runtime,
            };
            let operations_as_requested: Vec<Value> = operations
                .iter()
                .map(|operation| serde_json::to_value(operation).unwrap_or_default())
                .collect();
            let comp_assets_named = executor.the_comp_assets_the_operations_name(&operations);
            let (idempotency_key, applied) =
                match the_idempotency_key_a_caller_sent(idempotency_key) {
                    Ok(idempotency_key) => {
                        let applied =
                            executor.apply(operations, mode, &author, idempotency_key.as_ref());
                        (idempotency_key, applied)
                    }
                    Err(refusal) => (None, Err(GraphTransactionRefusal::from(refusal))),
                };
            applied.map_err(|refusal| {
                let refusal = refusal.into_the_refusal_on_the_wire(action_name);
                if let Some(project) =
                    executor.the_project_of_the_first_comp_asset_of(&comp_assets_named)
                {
                    project_actions_refused.keep_and_announce(
                        &project_repositories,
                        project,
                        ProjectActionTheRuntimeRefused {
                            author: &author,
                            mode: mode.on_the_wire(),
                            operations_as_requested,
                            idempotency_key: idempotency_key.as_ref(),
                            refusal: refusal.clone(),
                        },
                    );
                }
                ControlOperationRefusal::RefusedAction(Box::new(refusal))
            })
        })
        .await
        .map_err(ControlOperationRefusal::the_task_did_not_finish(format!(
            "{action_name} failed: the transaction"
        )))?
    }
}

/// Refuses a `project_directory` that is not absolute, since the runtime cannot see the caller's
/// working directory.
pub(crate) fn refuse_a_relative_project_directory(
    project_directory: &std::path::Path,
) -> Result<(), String> {
    if project_directory.is_absolute() {
        return Ok(());
    }
    Err(format!(
        "`project_directory` must be an absolute path; got `{}`",
        project_directory.display()
    ))
}

/// The author a change names: the caller's own, or the agent the request's client named itself.
pub(crate) fn the_author_of_a_change(
    author: Option<ProjectTransactionAuthorArgument>,
    request_origin: &ControlRequestOrigin,
) -> ProjectTransactionAuthor {
    let (kind, name, request) = match author {
        Some(ProjectTransactionAuthorArgument {
            kind,
            name,
            request,
        }) => (kind, name, request),
        None => (ProjectTransactionAuthorKindArgument::Agent, None, None),
    };
    ProjectTransactionAuthor {
        kind: match kind {
            ProjectTransactionAuthorKindArgument::Person => ProjectTransactionAuthorKind::Person,
            ProjectTransactionAuthorKindArgument::Agent => ProjectTransactionAuthorKind::Agent,
        },
        name: name.unwrap_or_else(|| {
            request_origin
                .client_name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| AUTHOR_NAME_OF_AN_UNNAMED_CLIENT.to_owned())
        }),
        request: request.map(|ProjectTransactionRequestArgument { id, text }| {
            ProjectTransactionRequest { id, text }
        }),
    }
}

/// Why a reach for a node of a project was refused: refused as an action, naming
/// `not_running_because`, when the node does not run, and otherwise coded and placed by the
/// engine's error.
pub(crate) fn the_refusal_of_a_reach_for_a_node(
    method_name: &str,
    refusal: streamlib::sdk::error::Error,
) -> ControlOperationRefusal {
    match &refusal {
        streamlib::sdk::error::Error::NodeOfAProjectIsNotRunning { runtime_words, .. } => {
            ControlOperationRefusal::RefusedAction(Box::new(
                RefusalCodeAndPlace::of_an_engine_error(&refusal)
                    .on_the_refusal_of(method_name, runtime_words.clone()),
            ))
        }
        _ => ControlOperationRefusal::of_an_engine_error(method_name, &refusal),
    }
}

#[cfg(test)]
mod tests;
