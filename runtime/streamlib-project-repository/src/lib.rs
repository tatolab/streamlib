// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project as a versioned repository of assets, which the runtime alone writes.

mod canonical_project_json;
mod comp_document_upgrade;
mod comp_fragment_references;
mod comp_graph_action;
mod comp_graph_default_port_and_variable_names;
mod comp_graph_document;
mod comp_graph_fragment_fold;
mod comp_graph_placed_comp_level;
mod comp_graph_placed_comp_ports;
mod comp_graph_studio_contract;
mod content_sha256;
mod core_project_import;
mod directory_link;
#[cfg(feature = "history")]
mod history_blobs_of_unchanged_files;
mod manifest_fields;
mod name_every_system_holds;
mod node_ui_manifest;
#[cfg(feature = "history")]
mod node_ui_manifest_check;
mod project_asset;
#[cfg(feature = "history")]
mod project_asset_file_bytes;
mod project_comp_document;
mod project_file;
mod project_file_access;
#[cfg(feature = "history")]
mod project_files_changed_outside_the_runtime_watch;
mod project_history_directory;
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
mod project_settings_change;
#[cfg(feature = "store")]
mod project_store;
mod project_transaction;
mod project_views;
mod sample_project;
mod tatolab_view_manifest;
mod tatolab_view_settings_as_inputs;
#[cfg(test)]
mod tatolab_view_settings_as_inputs_tests;
#[cfg(feature = "history")]
mod view_manifest_check;

pub use canonical_project_json::canonical_project_json_bytes;
pub use comp_document_upgrade::{
    NODE_INPUT_VALUES_KEY, NODE_KEYS_FOLDED_INTO_INPUT_VALUES, comp_document_in_the_current_shape,
    fold_into_input_values, upgrade_comp_document_in_place,
};
pub use comp_fragment_references::{
    CompDocumentsAnEditStaged, comp_assets_another_comp_of_the_project_places,
    comp_assets_of_the_project_a_graph_document_places, graph_document_as_its_project_reads_it,
    graph_document_holds_a_comp_fragment, the_comp_document_of_an_import,
    the_comps_a_live_graph_places, the_fragment_a_comp_fragment_places,
};
pub use comp_graph_action::{
    CompGraphAction, CompGraphActionLinkEnd, DEPENDENCY_COMP_ARGUMENT_DESCRIPTION,
    DEPENDENCY_COMP_NAME_ARGUMENT_DESCRIPTION, DEPENDENCY_PROJECT_ARGUMENT_DESCRIPTION,
    GRAPH_EDIT_COMP_ARGUMENT_DESCRIPTION, GRAPH_EDIT_LEVEL_ARGUMENT_DESCRIPTION,
    GRAPH_EDIT_NODE_ARGUMENT_DESCRIPTION, GROUP_ARGUMENT_DESCRIPTION,
    GROUP_COLOR_ARGUMENT_DESCRIPTION, GROUP_DESCRIPTION_ARGUMENT_DESCRIPTION,
    GROUP_TITLE_ARGUMENT_DESCRIPTION, GraphEditComp,
    IMPORT_GRAPH_GENERATOR_GENERATOR_ARGUMENT_DESCRIPTION,
    IMPORT_GRAPH_GENERATOR_NAME_ARGUMENT_DESCRIPTION, NODE_INPUT_ARGUMENT_DESCRIPTION,
    NODE_INPUT_MEMBER_ARGUMENT_DESCRIPTION, NODE_INPUT_VALUE_ARGUMENT_DESCRIPTION,
    NODE_STUDIO_FIELDS_ARGUMENT_DESCRIPTION, NOTE_ARGUMENT_DESCRIPTION,
    NOTE_POSITION_ARGUMENT_DESCRIPTION, NOTE_SIZE_ARGUMENT_DESCRIPTION,
    NOTE_TEXT_ARGUMENT_DESCRIPTION, PinGroupEdit,
};
pub use comp_graph_default_port_and_variable_names::{
    GET_VARIABLE_NODE_TYPE, GET_VARIABLE_SET_VARIABLE_CONFIG_KEY, GRAPH_VARIABLE_NAME_CONFIG_KEY,
    SET_VARIABLE_NODE_TYPE, config_holding_the_default_name_of_a_graph_port_or_variable,
    the_input_values_of_a_get_reading,
};
pub use comp_graph_document::{
    COMP_NODE_HELD_COMP_CONFIG_KEY, COMP_NODE_TYPE, CompGraphDocument, CompGraphDocumentGroup,
    CompGraphDocumentLink, CompGraphDocumentLinkEnd, CompGraphDocumentNode,
    CompGraphFragmentPlacement, CompGraphGroupFields, CompGraphOperation, GRAPH_INPUT_NODE_TYPE,
    GRAPH_INTERFACE_PIN_TYPE_SETTING, GRAPH_INTERFACE_PORT_CONFIG_KEY,
    GRAPH_INTERFACE_VALUE_PORT_NAME, GRAPH_OUTPUT_NODE_TYPE, NodeNotRead,
    PREVIOUS_VALUE_NODE_INPUT_PORT, PREVIOUS_VALUE_NODE_OUTPUT_PORT, PREVIOUS_VALUE_NODE_TYPE,
    asset_references_made_references_into_the_import, assets_a_nodes_input_values_reference,
    fragment_with_each_node_uuid_kept_by_its_name, input_values_after_the_set,
    is_a_graph_interface_node_type, is_a_node_type_of_the_graph_itself,
    the_input_value_after_the_set, the_input_value_held_on,
    the_value_held_on_the_input_or_its_member,
};
pub use comp_graph_fragment_fold::{
    CompGraphDocumentValueAtItsPosition, CompGraphFragmentFold,
    CompGraphSelectionCollapsedIntoAPlacedComp,
};
pub use comp_graph_placed_comp_level::CompGraphLevelOfAPlacedComp;
pub use comp_graph_studio_contract::{
    CompGraphDocumentNote, CompGraphNodeStudioFields, CompGraphNoteFields, STUDIO_CONTRACT_VERSION,
    StudioCanvasPair,
};
pub use content_sha256::content_sha256_of;
pub use core_project_import::{
    CORE_PROJECT_IMPORT_FOLDER, every_import_a_project_resolves, link_the_core_project_into,
    link_the_core_project_into_each_import_of, the_core_project_link_in,
    the_core_project_linked_into,
};
pub use directory_link::{link_a_directory, remove_a_directory_link, stands_for_a_directory};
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
pub use project_comp_document::{
    COMP_DOCUMENT_ASSET_KEY, COMP_DOCUMENT_CLOCK_KEY, COMP_DOCUMENT_DISPLAY_NAME_KEY,
    COMP_DOCUMENT_GRAPHICS_FRAMES_IN_FLIGHT_KEY, CompThatDoesNotRead,
    PROJECT_ROOT_COMPS_THAT_DO_NOT_READ_KEY, PROJECT_ROOT_GRAPH_DOCUMENT_KEY,
    PROJECT_ROOT_GRAPH_DOCUMENT_PATH, ProjectCompDocument, project_comp_documents,
    the_project_root_graph_document, the_top_level_comp_documents, the_top_level_comps_that_read,
    the_top_level_ones_of,
};
pub use project_file::{
    BUILT_IN_OCIO_SCHEME, OcioName, PROJECT_FILE_NAME, ProjectImport, THIS_RUNTIME_VERSION,
    TatolabProjectFile,
};
pub use project_file_access::{
    ProjectFileListed, ProjectRelativeFilePath, project_files_a_listing_shows,
};
pub use project_history_directory::{
    PROJECT_HISTORY_DIRECTORY, refuse_a_project_directory_with_no_room_for_its_history,
};
#[cfg(feature = "history")]
pub use project_history_repository::{
    PROJECT_HISTORY_BRANCH, PROJECT_TRANSACTION_COMMIT_TRAILER, ProjectHistoryCommit,
    ProjectHistoryCommitWritten, ProjectHistoryRepository,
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
    DISTRIBUTIONS_EVERY_RUNTIME_CARRIES, FirstPartyModuleLinkAPyprojectNames,
    PROJECT_CARRIED_WHEELS_LINK, PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY, PYPROJECT_FILE_NAME,
    a_pyproject_names_a_uv_find_links_folder, distribution_names_are_one,
    distributions_a_pyproject_sources, first_party_module_links_a_pyproject_names,
    module_requirements_an_index_serves, pyproject_naming_a_uv_find_links_folder,
    pyproject_requiring_each_first_party_module, pyproject_with_each_import_as_a_uv_path_source,
};
#[cfg(feature = "history")]
pub use project_repositories_open_in_this_runtime::{
    EditJustAppliedToAProject, ProjectChangeFeedAnnouncement, ProjectChangeOnTheFeed,
    ProjectFilesWatchedWhileHeld, ProjectRepositoriesOpenInThisRuntime,
    ProjectRepositoryOneWriterAtATime, ToldOfEachEditApplied,
};
#[cfg(feature = "history")]
pub use project_repository::{
    CoreProjectDirectoryTheRuntimeCarries, ModuleArchiveImport, ModuleArchivesTheRuntimeFetches,
    ProjectImportListed, ProjectPythonRequirementsLock, ProjectRepository, ValueOfAChange,
};
pub use project_repository_refusal::ProjectRepositoryRefusal;
pub use project_runtime_version_last_updated_with::{
    record_the_project_updated_with_this_runtime,
    the_runtime_version_the_project_was_last_updated_with,
};
pub use project_settings_change::{ProjectSettingsAction, ProjectSettingsOperation};
#[cfg(feature = "store")]
pub use project_store::{
    PROJECT_STORE_FILE_NAME, PROJECT_STORE_WRITE_DEBOUNCE_WINDOW, ProjectStore,
    ProjectStoreRefusal, ProjectStoreTableName,
};
pub use project_transaction::{
    AppliedProjectTransaction, GraphOperationOnAComp, PROJECT_TRANSACTION_FORMAT_VERSION,
    ProjectAction, ProjectActionApplyOutcome, ProjectActionIdempotencyKey, ProjectAssetAction,
    ProjectAssetContent, ProjectAssetImportSource, ProjectAssetOperation,
    ProjectCompDocumentOperation, ProjectFileContent, ProjectFileOperation, ProjectImportFiles,
    ProjectImportOperation, ProjectOperation, ProjectTransaction,
    ProjectTransactionAsSentAndAnswered, ProjectTransactionAuthor, ProjectTransactionAuthorKind,
    ProjectTransactionLineage, ProjectTransactionLinkMadeUnjudged,
    ProjectTransactionNodeInsertedOnALink, ProjectTransactionRequest, ProjectTransactionReversal,
    ProjectTransactionUndoState,
};
pub use project_views::{
    PROJECT_VIEWS_DIRECTORY, ProjectBringingAView, ProjectViewFolderRead,
    TATOLAB_VIEW_MANIFEST_FILE_NAME, every_view_a_project_and_its_imports_bring, the_view_type_of,
};
pub use sample_project::{
    SAMPLE_PROJECT_MAIN_COMP_DOCUMENT_PATH, SampleProjectListed,
    SampleProjectTheRuntimeUnitCarries, every_sample_project_in, the_sample_project_named,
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
