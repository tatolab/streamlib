// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project as a versioned repository of assets, which the runtime alone writes.

mod canonical_project_json;
mod content_sha256;
mod core_project_import;
mod manifest_fields;
mod node_ui_manifest;
#[cfg(feature = "history")]
mod node_ui_manifest_check;
mod project_asset;
#[cfg(feature = "history")]
mod project_asset_file_bytes;
mod project_file;
mod project_file_access;
#[cfg(feature = "history")]
mod project_files_changed_outside_the_runtime_watch;
#[cfg(feature = "history")]
mod project_history_repository;
#[cfg(feature = "history")]
mod project_import_copy;
mod project_import_folders;
#[cfg(test)]
mod project_import_folders_tests;
mod project_node_ui_elements;
mod project_pyproject_import_sources;
#[cfg(feature = "history")]
mod project_repositories_open_in_this_runtime;
#[cfg(feature = "history")]
mod project_repository;
mod project_repository_refusal;
mod project_runtime_version_last_updated_with;
#[cfg(feature = "store")]
mod project_store;
mod project_stream_document;
mod project_transaction;
mod project_views;
mod sample_project;
mod stream_document_upgrade;
mod stream_fragment_references;
mod stream_graph_action;
mod stream_graph_default_port_and_variable_names;
mod stream_graph_document;
mod stream_graph_fragment_fold;
mod stream_graph_placed_stream_level;
mod stream_graph_placed_stream_ports;
mod stream_graph_studio_contract;
mod tatolab_view_manifest;
mod tatolab_view_settings_as_inputs;
#[cfg(test)]
mod tatolab_view_settings_as_inputs_tests;
#[cfg(feature = "history")]
mod view_manifest_check;

pub use canonical_project_json::canonical_project_json_bytes;
pub use content_sha256::content_sha256_of;
pub use core_project_import::{
    CORE_PROJECT_IMPORT_FOLDER, every_import_a_project_resolves, link_the_core_project_into,
    link_the_core_project_into_each_import_of, the_core_project_link_in,
    the_core_project_linked_into,
};
pub use manifest_fields::is_a_path_inside_its_own_folder;
pub use node_ui_manifest::{
    NODE_UI_CONTRACT_READ_MINOR, NODE_UI_DIRECTORY, NODE_UI_MANIFEST_FILE_NAME,
    read_node_ui_manifest,
};
#[cfg(feature = "history")]
pub use node_ui_manifest_check::{
    ModuleNotRead, ModuleThatDeclares, NodeUiManifestToCheck, WhatTheProjectsModulesDeclare,
    the_findings_of_a_node_ui_manifest, the_node_ui_manifest_a_check_reads,
    the_path_of_a_projects_own_node_ui_manifest,
};
pub use project_asset::{
    ASSET_SIDECAR_FILE_SUFFIX, GRAPH_DOCUMENT_FILE_SUFFIX, PROJECT_IMPORTS_DIRECTORY, ProjectAsset,
    ProjectAssetKind, ProjectAssetSidecar, ProjectRelativeAssetPath,
    every_asset_uuid_the_project_holds, the_file_of_an_asset,
};
#[cfg(feature = "history")]
pub use project_asset_file_bytes::{PROJECT_UPLOADS_DIRECTORY, the_upload_file_of};
pub use project_file::{
    BUILT_IN_OCIO_SCHEME, OcioName, PROJECT_FILE_NAME, ProjectImport, THIS_RUNTIME_VERSION,
    TatolabProjectFile,
};
pub use project_file_access::{
    ProjectFileListed, ProjectRelativeFilePath, project_files_a_listing_shows,
};
#[cfg(feature = "history")]
pub use project_history_repository::{
    PROJECT_HISTORY_BRANCH, PROJECT_HISTORY_DIRECTORY, PROJECT_TRANSACTION_COMMIT_TRAILER,
    ProjectHistoryCommit, ProjectHistoryCommitWritten, ProjectHistoryRepository,
};
#[cfg(feature = "history")]
pub use project_import_copy::the_module_release_an_archive_url_names;
pub use project_import_folders::{
    every_unrecorded_import_folder_in, the_file_of_an_imported_asset, the_folder_of_an_import,
};
pub use project_node_ui_elements::{
    NodeUiManifestFileRead, ProjectNodeUiElementsListed, ProjectNodeUiManifestRead,
    every_node_ui_element_a_project_and_its_imports_bring, the_node_ui_manifest_file_read,
};
pub use project_pyproject_import_sources::{
    FirstPartyModuleDeclaredByAProject, PROJECT_CARRIED_WHEELS_LINK,
    PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY, PYPROJECT_FILE_NAME, distribution_names_are_one,
    first_party_module_links_a_pyproject_names, module_requirements_an_index_serves,
    pyproject_with_each_first_party_module_as_a_uv_path_source,
    pyproject_with_each_import_as_a_uv_path_source,
    pyproject_with_the_carried_wheels_as_a_uv_find_links_source,
};
#[cfg(feature = "history")]
pub use project_repositories_open_in_this_runtime::{
    ProjectChangeFeedAnnouncement, ProjectChangeOnTheFeed, ProjectFilesWatchedWhileHeld,
    ProjectRepositoriesOpenInThisRuntime, ProjectRepositoryOneWriterAtATime,
};
#[cfg(feature = "history")]
pub use project_repository::{
    CoreProjectDirectoryTheRuntimeCarries, ModuleArchiveImport, ModuleArchivesTheRuntimeFetches,
    ProjectImportListed, ProjectPythonRequirementsLock, ProjectRepository,
};
pub use project_repository_refusal::ProjectRepositoryRefusal;
pub use project_runtime_version_last_updated_with::{
    record_the_project_updated_with_this_runtime,
    the_runtime_version_the_project_was_last_updated_with,
};
#[cfg(feature = "store")]
pub use project_store::{
    PROJECT_STORE_FILE_NAME, PROJECT_STORE_WRITE_DEBOUNCE_WINDOW, ProjectStore,
    ProjectStoreRefusal, ProjectStoreTableName,
};
pub use project_stream_document::{
    CompThatDoesNotRead, PROJECT_ROOT_COMPS_THAT_DO_NOT_READ_KEY, PROJECT_ROOT_GRAPH_DOCUMENT_KEY,
    PROJECT_ROOT_GRAPH_DOCUMENT_PATH, ProjectStreamDocument, STREAM_DOCUMENT_ASSET_KEY,
    STREAM_DOCUMENT_CLOCK_KEY, STREAM_DOCUMENT_DISPLAY_NAME_KEY, project_stream_documents,
    the_project_root_graph_document, the_top_level_comps_that_read, the_top_level_ones_of,
    the_top_level_stream_documents,
};
pub use project_transaction::{
    AppliedProjectTransaction, PROJECT_TRANSACTION_FORMAT_VERSION, ProjectAction,
    ProjectActionApplyOutcome, ProjectActionIdempotencyKey, ProjectAssetAction,
    ProjectAssetContent, ProjectAssetImportSource, ProjectAssetOperation, ProjectFileContent,
    ProjectFileOperation, ProjectImportFiles, ProjectImportOperation, ProjectOperation,
    ProjectSettingsAction, ProjectSettingsOperation, ProjectStreamDocumentOperation,
    ProjectTransaction, ProjectTransactionAsSentAndAnswered, ProjectTransactionAuthor,
    ProjectTransactionAuthorKind, ProjectTransactionLineage, ProjectTransactionLinkMadeUnjudged,
    ProjectTransactionNodeInsertedOnALink, ProjectTransactionReversal, ProjectTransactionUndoState,
    StreamGraphOperationOnAStream,
};
pub use project_views::{
    PROJECT_VIEWS_DIRECTORY, ProjectBringingAView, ProjectViewFolderRead,
    TATOLAB_VIEW_MANIFEST_FILE_NAME, every_view_a_project_and_its_imports_bring, the_view_type_of,
};
pub use sample_project::{
    SAMPLE_PROJECT_MAIN_STREAM_DOCUMENT_PATH, SampleProjectListed,
    SampleProjectTheRuntimeUnitCarries, every_sample_project_in, the_sample_project_named,
};
pub use stream_document_upgrade::{
    NODE_INPUT_VALUES_KEY, NODE_KEYS_FOLDED_INTO_INPUT_VALUES, fold_into_input_values,
    stream_document_in_the_current_shape, upgrade_stream_document_in_place,
};
pub use stream_fragment_references::{
    StreamDocumentsAnEditStaged, graph_document_as_its_project_reads_it,
    graph_document_holds_a_stream_fragment, stream_assets_another_stream_of_the_project_places,
    stream_assets_of_the_project_a_graph_document_places, the_fragment_a_stream_fragment_places,
    the_stream_document_of_an_import, the_streams_a_live_graph_places,
};
pub use stream_graph_action::{
    DEPENDENCY_PROJECT_ARGUMENT_DESCRIPTION, DEPENDENCY_STREAM_ARGUMENT_DESCRIPTION,
    DEPENDENCY_STREAM_NAME_ARGUMENT_DESCRIPTION, GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION,
    GRAPH_EDIT_NODE_ARGUMENT_DESCRIPTION, GRAPH_EDIT_STREAM_ARGUMENT_DESCRIPTION,
    GROUP_ARGUMENT_DESCRIPTION, GROUP_COLOR_ARGUMENT_DESCRIPTION,
    GROUP_DESCRIPTION_ARGUMENT_DESCRIPTION, GROUP_TITLE_ARGUMENT_DESCRIPTION, GraphEditStream,
    IMPORT_GRAPH_GENERATOR_GENERATOR_ARGUMENT_DESCRIPTION,
    IMPORT_GRAPH_GENERATOR_NAME_ARGUMENT_DESCRIPTION, NODE_INPUT_ARGUMENT_DESCRIPTION,
    NODE_INPUT_MEMBER_ARGUMENT_DESCRIPTION, NODE_INPUT_VALUE_ARGUMENT_DESCRIPTION,
    NODE_STUDIO_FIELDS_ARGUMENT_DESCRIPTION, NOTE_ARGUMENT_DESCRIPTION,
    NOTE_POSITION_ARGUMENT_DESCRIPTION, NOTE_SIZE_ARGUMENT_DESCRIPTION,
    NOTE_TEXT_ARGUMENT_DESCRIPTION, PinGroupEdit, StreamGraphAction, StreamGraphActionLinkEnd,
};
pub use stream_graph_default_port_and_variable_names::{
    GET_VARIABLE_NODE_TYPE, GET_VARIABLE_SET_VARIABLE_CONFIG_KEY, GRAPH_VARIABLE_NAME_CONFIG_KEY,
    SET_VARIABLE_NODE_TYPE, config_holding_the_default_name_of_a_graph_port_or_variable,
    the_input_values_of_a_get_reading,
};
pub use stream_graph_document::{
    GRAPH_INPUT_NODE_TYPE, GRAPH_INTERFACE_PIN_TYPE_SETTING, GRAPH_INTERFACE_PORT_CONFIG_KEY,
    GRAPH_INTERFACE_VALUE_PORT_NAME, GRAPH_OUTPUT_NODE_TYPE, NodeNotRead,
    PREVIOUS_VALUE_NODE_INPUT_PORT, PREVIOUS_VALUE_NODE_OUTPUT_PORT, PREVIOUS_VALUE_NODE_TYPE,
    STREAM_FRAGMENT_HELD_STREAM_CONFIG_KEY, STREAM_FRAGMENT_NODE_TYPE, StreamGraphDocument,
    StreamGraphDocumentGroup, StreamGraphDocumentLink, StreamGraphDocumentLinkEnd,
    StreamGraphDocumentNode, StreamGraphFragmentPlacement, StreamGraphGroupFields,
    StreamGraphOperation, asset_references_made_references_into_the_import,
    assets_a_nodes_input_values_reference, fragment_with_each_node_uuid_kept_by_its_name,
    input_values_after_the_set, is_a_graph_interface_node_type, is_a_node_type_of_the_graph_itself,
    the_input_value_after_the_set, the_input_value_held_on,
    the_value_held_on_the_input_or_its_member,
};
pub use stream_graph_fragment_fold::{
    StreamGraphDocumentValueAtItsPosition, StreamGraphFragmentFold,
    StreamGraphSelectionCollapsedIntoAPlacedStream,
};
pub use stream_graph_placed_stream_level::StreamGraphLevelOfAPlacedStream;
pub use stream_graph_studio_contract::{
    STUDIO_CONTRACT_VERSION, StreamGraphDocumentNote, StreamGraphNodeStudioFields,
    StreamGraphNoteFields, StudioCanvasPair,
};
pub use streamlib_node_schema::CONSTANT_NODE_TYPE;

/// The directory inside a project that holds what the runtime keeps for it: history, content,
/// staged imports and the project's store.
pub const PROJECT_RUNTIME_DIRECTORY: &str = ".tatolab";
pub use tatolab_view_manifest::{
    TatolabViewAcceptedFiles, TatolabViewCapability, TatolabViewDeclaredPort, TatolabViewManifest,
    TatolabViewPlacement, TatolabViewPortFamily, VIEW_CONTRACT_READ_MAJOR,
    VIEW_CONTRACT_READ_MINOR, a_panel_writes, is_a_type_a_panel_writes_a_value_of,
    read_tatolab_view_manifest,
};
pub use tatolab_view_settings_as_inputs::TatolabViewSettingInput;
#[cfg(feature = "history")]
pub use view_manifest_check::{ViewManifestsChecked, check_a_projects_view_manifests};
