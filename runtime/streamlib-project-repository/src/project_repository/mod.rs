// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBinding, ExternalControlTarget, MidiControlMessageKind,
};
use streamlib_runtime_client_contract::once_no_program_holds_it::{
    move_once_no_program_holds_it, remove_a_file_once_no_program_holds_it,
};
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use serde_json::Value;
use uuid::Uuid;

use crate::PROJECT_RUNTIME_DIRECTORY;
use crate::canonical_project_json::canonical_project_json_bytes;
use crate::comp_document_upgrade::recorded_transaction::upgrade_recorded_transaction_in_place;
use crate::comp_graph_document::{CompGraphDocument, assets_a_nodes_input_values_reference};
use crate::content_sha256::content_sha256_of;
use crate::core_project_import::every_import_a_project_resolves;
use crate::project_asset::{
    ASSET_SIDECAR_FILE_SUFFIX, DIRECTORIES_A_PROJECT_SCAN_SKIPS, GRAPH_DOCUMENT_FILE_SUFFIX,
    PROJECT_IMPORTS_DIRECTORY, ProjectAsset, ProjectAssetKind, ProjectAssetSidecar,
    ProjectRelativeAssetPath, is_a_media_texture_or_scene_file_too_large_for_history,
    project_files_ending_with, project_files_the_history_may_record, read_every_asset_sidecar,
};
use crate::project_asset_file_bytes::{
    AssetFileBytesRecorded, PROJECT_UPLOADS_DIRECTORY, copy_the_file_into_the_uploads_hashing_it,
    is_a_sha256_digest, the_bytes_recorded_of_the_file_at, the_upload_file_of,
};
use crate::project_comp_document::{COMP_DOCUMENT_ASSET_KEY, project_comp_documents};
use crate::project_file::{
    PROJECT_FILE_NAME, ProjectImport, THIS_RUNTIME_VERSION, TatolabProjectFile,
};
use crate::project_file_access::{
    ProjectFileListed, ProjectRelativeFilePath, project_files_listed_under_a_checked_folder,
};
use crate::project_history_directory::{
    PROJECT_HISTORY_DIRECTORY, refuse_a_project_directory_with_no_room_for_its_history,
};
use crate::project_history_repository::{
    PROJECT_TRANSACTION_COMMIT_TRAILER, ProjectHistoryCommit, ProjectHistoryCommitWritten,
    ProjectHistoryRepository, TrackedFile,
};
use crate::project_import_copy::{
    PROJECT_IMPORT_STAGING_DIRECTORY, copy_the_files_a_project_copy_carries,
    files_an_import_carries, files_edited_since_the_copy, refuse_a_new_import_folder_name,
    refuse_an_import_folder_name, sha256_of_each_file_under, stage_a_copy_of_the_project_source,
    the_import_folder_in, the_import_folder_named_after, unpack_a_project_archive_as_a_new_project,
    version_of_the_copied_files,
};
use crate::project_pyproject_import_sources::{
    PYPROJECT_FILE_NAME, pyproject_with_each_import_as_a_uv_path_source,
};
use crate::project_repository_refusal::ProjectRepositoryRefusal;
use crate::project_settings_change::ProjectSettingsAction;
use crate::project_transaction::{
    AppliedProjectTransaction, GraphOperationOnAComp, PROJECT_TRANSACTION_FORMAT_VERSION,
    ProjectAction, ProjectActionApplyOutcome, ProjectActionIdempotencyKey, ProjectAssetAction,
    ProjectAssetContent, ProjectAssetImportSource, ProjectAssetOperation,
    ProjectCompDocumentOperation, ProjectFileContent, ProjectFileOperation, ProjectImportFiles,
    ProjectImportOperation, ProjectOperation, ProjectTransaction,
    ProjectTransactionAsSentAndAnswered, ProjectTransactionAuthor,
    ProjectTransactionEnvelopeHeader, ProjectTransactionLineage, ProjectTransactionReversal,
    ProjectTransactionUndoState,
};
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

mod asset_effects;
mod asset_operations;
mod assets_and_transactions;
mod creating_and_opening;
mod imports_and_dependencies;
pub use imports_and_dependencies::ModuleArchiveImport;
mod comp_documents;
mod node_ui_elements_created;
mod pending_changes;
pub use pending_changes::ValueOfAChange;
mod placed_comp_ports;
mod project_files;
mod undo_and_redo;

/// An import as `import_listing` answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectImportListed {
    /// The import as the project file records it.
    pub import: ProjectImport,
    /// Each file of its folder edited since its copy, or why its folder could not be read.
    pub edited_files: Result<Vec<String>, String>,
    /// When a check for newer was asked, the version its source holds now, or why the source
    /// could not be read.
    pub version_on_the_source: Option<Result<String, String>>,
}

/// The file uv locks a project's Python requirements in, beside its `pyproject.toml`.
const UV_LOCK_FILE_NAME: &str = "uv.lock";

/// Where a file write's bytes wait, relative to the project, until its transaction moves them
/// into place.
const PROJECT_FILE_WRITE_STAGING_DIRECTORY: &str = ".tatolab/staged-file-writes";

/// What the host hands a project to lock the Python requirements of the project in a
/// directory with, refused in the resolver's own words when they cannot be resolved.
pub type ProjectPythonRequirementsLock = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

/// What the host hands a project to learn where the core project its runtime carries is, when
/// it carries one.
pub type CoreProjectDirectoryTheRuntimeCarries = Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>;

/// What the host hands a project to fetch the module archive an import names by its `https://`
/// URL, such as `https://get.tatolab.com/modules/tatolab-camera-0.72.13.zip`: the `.zip` on this
/// machine it is kept at, or why it could not be fetched.
pub type ModuleArchivesTheRuntimeFetches =
    Arc<dyn Fn(&str) -> Result<PathBuf, String> + Send + Sync>;

/// A project the runtime opened: the one writer of its files, its imports and its history.
pub struct ProjectRepository {
    project_directory: PathBuf,
    project_file: TatolabProjectFile,
    assets_by_uuid: BTreeMap<Uuid, ProjectAsset>,
    history: ProjectHistoryRepository,
    python_requirements_lock: Option<ProjectPythonRequirementsLock>,
    core_project_directory_the_runtime_carries: Option<CoreProjectDirectoryTheRuntimeCarries>,
    module_archives_the_runtime_fetches: Option<ModuleArchivesTheRuntimeFetches>,
    asset_files_waiting_for_their_import: BTreeMap<Uuid, AssetFileWaitingForItsImport>,
    commit_of_each_idempotency_key: HashMap<ProjectActionIdempotencyKey, String>,
}

/// The bytes an import of an asset moves to its path once the transaction applies.
struct AssetFileWaitingForItsImport {
    file: PathBuf,
    removed_when_the_import_is_refused: bool,
}

enum PerformedImportEffect {
    /// The import's folder was placed, replacing the folder named beside where it was set aside.
    Placed {
        import_folder: PathBuf,
        replaced: Option<(PathBuf, Option<PathBuf>)>,
    },
    /// The import's folder was set aside.
    TakenOut {
        import_folder: PathBuf,
        set_aside: Option<PathBuf>,
    },
}

enum PerformedAssetEffect {
    Operation(ProjectAssetOperation),
    ImportThatPlacedItsFile {
        asset: ProjectAsset,
        moved_from: PathBuf,
    },
    DeleteThatSetItsFileAside {
        asset: ProjectAsset,
        set_aside: PathBuf,
    },
}

/// One change a caller asked of a project's assets as the operation it stages, with the file
/// its import moves into place.
struct StagedAssetChange {
    operation: ProjectOperation,
    asset_file_waiting_for_its_import: Option<(Uuid, AssetFileWaitingForItsImport)>,
}

impl StagedAssetChange {
    fn of(asset_operation: ProjectAssetOperation) -> Self {
        Self {
            operation: ProjectOperation::Asset(asset_operation),
            asset_file_waiting_for_its_import: None,
        }
    }
}

/// Remove the file each delete of a committed transaction set aside.
fn remove_what_asset_effects_set_aside(performed_effects: Vec<PerformedAssetEffect>) {
    for performed in performed_effects {
        let PerformedAssetEffect::DeleteThatSetItsFileAside { set_aside, .. } = performed else {
            continue;
        };
        if let Err(not_removed) = remove_a_file_once_no_program_holds_it(&set_aside) {
            tracing::warn!(
                set_aside = %set_aside.display(),
                %not_removed,
                "could not remove the file of an asset a committed transaction deleted"
            );
        }
    }
}

/// A file's path — a graph document's or another of the project's — and the bytes it held
/// before a transaction wrote it, `None` when it did not exist.
type ProjectFileAsItWasBeforeAWrite = (PathBuf, Option<Vec<u8>>);

/// The commit each idempotency key in `history` was recorded under, read from each trailer's
/// envelope alone so a record in a newer format still yields its key.
fn the_commit_of_each_idempotency_key_in(
    history: &ProjectHistoryRepository,
) -> Result<HashMap<ProjectActionIdempotencyKey, String>, ProjectRepositoryRefusal> {
    let mut commit_of_each_idempotency_key = HashMap::new();
    for history_commit in history.commits_newest_first()? {
        let Some(transaction_json) = the_transaction_trailer_of(&history_commit.message) else {
            continue;
        };
        let envelope: ProjectTransactionEnvelopeHeader =
            match serde_json::from_str(transaction_json) {
                Ok(envelope) => envelope,
                Err(unreadable) => {
                    tracing::warn!(
                        commit = %history_commit.commit,
                        %unreadable,
                        "a transaction trailer has no readable envelope; its key is not indexed"
                    );
                    continue;
                }
            };
        if let Some(idempotency_key) = envelope.idempotency_key {
            commit_of_each_idempotency_key
                .entry(idempotency_key)
                .or_insert(history_commit.commit);
        }
    }
    Ok(commit_of_each_idempotency_key)
}

/// The transaction JSON a commit message carries in its trailer, if it carries one.
fn the_transaction_trailer_of(commit_message: &str) -> Option<&str> {
    commit_message.lines().find_map(|line| {
        line.strip_prefix(PROJECT_TRANSACTION_COMMIT_TRAILER)?
            .strip_prefix(": ")
    })
}

/// The transaction a commit's trailer records, one of an older format read in the forms this
/// runtime records; one of a newer format is refused by name.
fn applied_transaction_read_from_its_trailer(
    transaction_json: &str,
    history_commit: ProjectHistoryCommit,
) -> Result<AppliedProjectTransaction, ProjectRepositoryRefusal> {
    let envelope: ProjectTransactionEnvelopeHeader = serde_json::from_str(transaction_json)?;
    if envelope.format_version > PROJECT_TRANSACTION_FORMAT_VERSION {
        return Err(
            ProjectRepositoryRefusal::TransactionFormatNewerThanThisRuntime {
                transaction: envelope.transaction,
                format_version: envelope.format_version,
                newest_format_version: PROJECT_TRANSACTION_FORMAT_VERSION,
            },
        );
    }
    let transaction: ProjectTransaction =
        if envelope.format_version < PROJECT_TRANSACTION_FORMAT_VERSION {
            let mut recorded: serde_json::Value = serde_json::from_str(transaction_json)?;
            upgrade_recorded_transaction_in_place(&mut recorded);
            serde_json::from_value(recorded)?
        } else {
            serde_json::from_str(transaction_json)?
        };
    Ok(AppliedProjectTransaction {
        transaction,
        commit: history_commit.commit,
        applied_at_unix_seconds: history_commit.committed_at_unix_seconds,
        took_effect_at: None,
    })
}

fn transaction_commit_message(
    transaction: &ProjectTransaction,
) -> Result<String, ProjectRepositoryRefusal> {
    Ok(format!(
        "{}\n\n{PROJECT_TRANSACTION_COMMIT_TRAILER}: {}\n",
        transaction.summary(),
        serde_json::to_string(transaction)?
    ))
}

/// `path` resolved through its nearest ancestor that exists, the rest appended as written.
fn the_nearest_existing_ancestor_resolved(
    path: &Path,
) -> Result<PathBuf, ProjectRepositoryRefusal> {
    let mut not_yet_existing = Vec::new();
    let mut ancestor = path;
    loop {
        match resolve_every_link_in(ancestor) {
            Ok(resolved) => {
                return Ok(not_yet_existing
                    .into_iter()
                    .rev()
                    .fold(resolved, |resolved, name| resolved.join(name)));
            }
            Err(_) => {
                let (Some(parent), Some(name)) = (ancestor.parent(), ancestor.file_name()) else {
                    return Ok(path.to_path_buf());
                };
                not_yet_existing.push(name.to_owned());
                ancestor = parent;
            }
        }
    }
}

/// Copy the folder `source` and everything under it to `destination`, which must not exist.
fn copy_a_folder_whole(source: &Path, destination: &Path) -> Result<(), ProjectRepositoryRefusal> {
    create_directory_and_its_missing_parents_at_the_process_umask(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let copied_to = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_a_folder_whole(&entry.path(), &copied_to)?;
        } else {
            std::fs::copy(entry.path(), copied_to)?;
        }
    }
    Ok(())
}

fn refuse_external_control_bindings_that_do_not_read(
    bindings: &[ExternalControlBinding],
) -> Result<(), ProjectRepositoryRefusal> {
    let mut named_before = BTreeSet::new();
    for binding in bindings {
        let why = if named_before.insert(binding.binding) {
            why_an_external_control_binding_does_not_read(binding)
        } else {
            Some("another binding of the project has its UUID")
        };
        if let Some(why) = why {
            return Err(
                ProjectRepositoryRefusal::ExternalControlBindingDoesNotRead {
                    binding: binding.binding,
                    why,
                },
            );
        }
    }
    Ok(())
}

fn why_an_external_control_binding_does_not_read(
    binding: &ExternalControlBinding,
) -> Option<&'static str> {
    match &binding.control {
        ExternalControl::Midi { channel, .. } if !(1..=16).contains(channel) => {
            return Some("a MIDI `channel` is from 1 to 16");
        }
        ExternalControl::Midi {
            message: MidiControlMessageKind::PitchBend,
            number: Some(_),
            ..
        } => return Some("a channel has one pitch bend, so it takes no `number`"),
        ExternalControl::Midi {
            message: MidiControlMessageKind::PitchBend,
            ..
        } => {}
        ExternalControl::Midi { number, .. } if number.is_none_or(|number| number > 127) => {
            return Some("a MIDI `number` is from 0 to 127");
        }
        ExternalControl::Osc { address, .. } if !address.starts_with('/') => {
            return Some("an OSC `address` begins with `/`");
        }
        ExternalControl::Key { code, .. } if code.trim().is_empty() => {
            return Some("a key needs its `code`");
        }
        ExternalControl::Event { name } if name.trim().is_empty() => {
            return Some("an event needs its `name`");
        }
        ExternalControl::Midi { .. }
        | ExternalControl::Osc { .. }
        | ExternalControl::Key { .. }
        | ExternalControl::Event { .. } => {}
    }
    if let ExternalControlTarget::Action { action } = &binding.target {
        if action.trim().is_empty() {
            return Some("an action needs its name");
        }
        let is_no_number = |end: &Option<Value>| end.as_ref().is_some_and(|end| !end.is_number());
        if is_no_number(&binding.low) || is_no_number(&binding.high) {
            return Some("`low` and `high` of an action are numbers");
        }
    }
    let low = binding.control_low.unwrap_or(0.0);
    let high = binding.control_high.unwrap_or(1.0);
    (low == high || !low.is_finite() || !high.is_finite())
        .then_some("`control_low` and `control_high` are two different numbers")
}

fn refuse_project_settings_the_project_cannot_hold(
    project_file: &TatolabProjectFile,
    assets: &BTreeMap<Uuid, ProjectAsset>,
) -> Result<(), ProjectRepositoryRefusal> {
    if project_file.name.trim().is_empty() {
        return Err(ProjectRepositoryRefusal::BlankProjectName);
    }
    for (node_type, group) in &project_file.node_type_groups {
        if node_type.trim().is_empty() {
            return Err(ProjectRepositoryRefusal::BlankNodeTypeMovedIntoAGroup);
        }
        if !TatolabProjectFile::is_a_node_type_group(group) {
            return Err(ProjectRepositoryRefusal::NodeTypeGroupIsNotAPath {
                node_type: node_type.clone(),
                group: group.clone(),
            });
        }
    }
    if let Some(ocio) = &project_file.ocio
        && TatolabProjectFile::ocio_named(ocio).is_none()
    {
        return Err(ProjectRepositoryRefusal::OcioIsNotAnOcioName { ocio: ocio.clone() });
    }
    refuse_external_control_bindings_that_do_not_read(&project_file.external_control_bindings)?;
    let Some(cover) = project_file.cover else {
        return Ok(());
    };
    let cover_asset = assets
        .get(&cover)
        .ok_or(ProjectRepositoryRefusal::NoSuchAsset(cover))?;
    if cover_asset.kind != ProjectAssetKind::Media {
        return Err(ProjectRepositoryRefusal::CoverIsNotAMediaAsset {
            asset: cover,
            kind: match cover_asset.kind {
                ProjectAssetKind::Media => "media",
                ProjectAssetKind::Scene => "scene",
                ProjectAssetKind::Data => "data",
                ProjectAssetKind::Comp => "comp",
            },
        });
    }
    Ok(())
}

fn apply_operation_to_assets(
    assets: &mut BTreeMap<Uuid, ProjectAsset>,
    operation: &ProjectAssetOperation,
) {
    match operation {
        ProjectAssetOperation::ImportAsset { asset } => {
            assets.insert(asset.asset, asset.clone());
        }
        ProjectAssetOperation::DeleteAsset { asset } => {
            assets.remove(&asset.asset);
        }
        ProjectAssetOperation::RelocateAsset { asset, to, .. } => {
            if let Some(relocated) = assets.get_mut(asset) {
                relocated.path = to.clone();
            }
        }
        ProjectAssetOperation::SetAssetSettings { asset, to, .. } => {
            if let Some(changed) = assets.get_mut(asset) {
                changed.import_settings = to.clone();
            }
        }
        ProjectAssetOperation::ReplaceAssetContent { asset, to, .. } => {
            if let Some(replaced) = assets.get_mut(asset) {
                replaced.content_sha256 = to.content_sha256.clone();
                replaced.content_byte_len = to.content_byte_len;
            }
        }
    }
}

fn refuse_input_values_referencing_an_asset_the_project_does_not_hold(
    assets: &BTreeMap<Uuid, ProjectAsset>,
    node: Uuid,
    input_values: &serde_json::Map<String, Value>,
) -> Result<(), ProjectRepositoryRefusal> {
    match assets_a_nodes_input_values_reference(input_values)
        .into_iter()
        .find(|referenced| !assets.contains_key(referenced))
    {
        Some(asset) => Err(ProjectRepositoryRefusal::ConfigReferencesNoAsset { node, asset }),
        None => Ok(()),
    }
}

fn refuse_a_graph_document_path(
    path: &ProjectRelativeAssetPath,
) -> Result<(), ProjectRepositoryRefusal> {
    if path.as_str().ends_with(GRAPH_DOCUMENT_FILE_SUFFIX) {
        return Err(ProjectRepositoryRefusal::AssetPathRefused {
            path: path.to_string(),
            why: "it names a comp's document, which only the comp verbs write",
        });
    }
    Ok(())
}

fn is_a_comp_document(path: &ProjectRelativeAssetPath) -> bool {
    path.as_str().ends_with(GRAPH_DOCUMENT_FILE_SUFFIX)
}

fn refuse_a_comp_document_path_without_its_suffix(
    path: &ProjectRelativeAssetPath,
) -> Result<(), ProjectRepositoryRefusal> {
    if !is_a_comp_document(path) {
        return Err(ProjectRepositoryRefusal::AssetPathRefused {
            path: path.to_string(),
            why: "a comp asset's graph document is named `<name>.comp.json`",
        });
    }
    Ok(())
}

/// Refuse `file_name` unless it names one visible file, with no folder.
fn refuse_an_import_file_name(file_name: &str) -> Result<(), ProjectRepositoryRefusal> {
    let refuse = |why: &'static str| ProjectRepositoryRefusal::ImportFileNameRefused {
        file_name: file_name.to_owned(),
        why,
    };
    if file_name.is_empty() {
        return Err(refuse("it is empty"));
    }
    if file_name.contains('/') || file_name.contains('\\') {
        return Err(refuse("it names a folder; send `asset_path` to choose one"));
    }
    if file_name.starts_with('.') {
        return Err(refuse("a hidden file is never an asset"));
    }
    Ok(())
}

fn refuse_a_path_another_asset_holds(
    assets: &BTreeMap<Uuid, ProjectAsset>,
    path: &ProjectRelativeAssetPath,
    except: Option<Uuid>,
) -> Result<(), ProjectRepositoryRefusal> {
    match assets.values().find(|asset| {
        asset.path.as_str().to_lowercase() == path.as_str().to_lowercase()
            && Some(asset.asset) != except
    }) {
        Some(holder) => Err(ProjectRepositoryRefusal::AssetPathHeldByAnotherAsset {
            path: path.to_string(),
            holder: holder.asset,
        }),
        None => Ok(()),
    }
}

fn value_references_the_import(value: &Value, project_text: &str) -> bool {
    match value {
        Value::Object(object) => {
            (object.contains_key("asset")
                && object.get("from").and_then(Value::as_str) == Some(project_text))
                || object
                    .values()
                    .any(|entry| value_references_the_import(entry, project_text))
        }
        Value::Array(items) => items
            .iter()
            .any(|item| value_references_the_import(item, project_text)),
        _ => false,
    }
}

fn value_references_the_asset(value: &Value, asset_text: &str) -> bool {
    match value {
        Value::Object(object) => {
            object.get("asset").and_then(Value::as_str) == Some(asset_text)
                || object
                    .values()
                    .any(|entry| value_references_the_asset(entry, asset_text))
        }
        Value::Array(items) => items
            .iter()
            .any(|item| value_references_the_asset(item, asset_text)),
        _ => false,
    }
}

/// The project enclosing `imported_directory` as its import of `imported_project`, with the
/// folder it holds it in: `<enclosing>/imports/<folder>` whose project file records it there.
fn the_project_enclosing_an_import(
    imported_directory: &Path,
    imported_project: Uuid,
) -> Option<(PathBuf, String)> {
    let folder = imported_directory.file_name()?.to_str()?.to_owned();
    let imports_folder = imported_directory.parent()?;
    if imports_folder.file_name()? != PROJECT_IMPORTS_DIRECTORY {
        return None;
    }
    let enclosing_directory = imports_folder.parent()?;
    let enclosing = TatolabProjectFile::read_from_project_directory(enclosing_directory).ok()?;
    enclosing
        .import_of(imported_project)
        .filter(|import| import.folder == folder)
        .map(|_| (enclosing_directory.to_path_buf(), folder))
}

fn apply_operation_to_imports(
    project_directory: &Path,
    project_file: &mut TatolabProjectFile,
    operation: &ProjectImportOperation,
) -> Result<(), ProjectRepositoryRefusal> {
    match operation {
        ProjectImportOperation::PlaceImport {
            import,
            replacing: None,
            ..
        } => {
            refuse_an_import_folder_name(&import.folder)?;
            if import.project == project_file.project {
                return Err(ProjectRepositoryRefusal::ProjectImportsItself(
                    import.project,
                ));
            }
            if project_file.import_of(import.project).is_some() {
                return Err(ProjectRepositoryRefusal::ImportAlreadyHeld(import.project));
            }
            if project_file
                .dependencies
                .iter()
                .any(|held| held.folder == import.folder)
                || the_import_folder_in(project_directory, &import.folder).exists()
            {
                return Err(ProjectRepositoryRefusal::ImportFolderAlreadyHeld {
                    folder: import.folder.clone(),
                });
            }
            project_file.dependencies.push(import.clone());
        }
        ProjectImportOperation::PlaceImport {
            import,
            replacing: Some(replaced),
            ..
        } => {
            refuse_an_import_folder_name(&import.folder)?;
            let held = project_file
                .dependencies
                .iter_mut()
                .find(|held| *held == replaced)
                .ok_or(ProjectRepositoryRefusal::NoSuchImport(replaced.project))?;
            *held = import.clone();
        }
        ProjectImportOperation::RemoveImport { import } => {
            if !project_file.dependencies.contains(import) {
                return Err(ProjectRepositoryRefusal::NoSuchImport(import.project));
            }
            project_file.dependencies.retain(|held| held != import);
        }
    }
    project_file
        .dependencies
        .sort_by(|left, right| left.folder.cmp(&right.folder));
    Ok(())
}

pub(crate) fn write_file_whole(path: &Path, bytes: &[u8]) -> Result<(), ProjectRepositoryRefusal> {
    if let Some(parent) = path.parent() {
        create_directory_and_its_missing_parents_at_the_process_umask(parent)?;
    }
    let partial = path.with_extension(format!("partial-{}", Uuid::new_v4()));
    if let Err(not_written) = std::fs::write(&partial, bytes) {
        let _ = remove_a_file_once_no_program_holds_it(&partial);
        return Err(not_written.into());
    }
    if let Err(error) = move_once_no_program_holds_it(&partial, path) {
        let _ = remove_a_file_once_no_program_holds_it(&partial);
        return Err(error.into());
    }
    Ok(())
}

/// Device and inode decide it, because a case-folding or normalizing filesystem such as APFS
/// resolves differently spelled paths to one file while `canonicalize` keeps their spellings.
#[cfg(unix)]
fn same_file(left: &Path, right: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(left), std::fs::metadata(right)) {
        (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(left: &Path, right: &Path) -> bool {
    match (resolve_every_link_in(left), resolve_every_link_in(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn refuse_a_project_directory_no_project_can_live_in(
    project_directory: &Path,
) -> Result<(), ProjectRepositoryRefusal> {
    if !project_directory.is_absolute() {
        return Err(ProjectRepositoryRefusal::ProjectDirectoryNotAbsolute(
            project_directory.to_path_buf(),
        ));
    }
    refuse_a_project_directory_with_no_room_for_its_history(project_directory)
}

fn refuse_an_author_without_a_name(
    author: &ProjectTransactionAuthor,
) -> Result<(), ProjectRepositoryRefusal> {
    if author.name.trim().is_empty() {
        return Err(ProjectRepositoryRefusal::AuthorWithoutAName);
    }
    match &author.request {
        Some(request) if request.id.trim().is_empty() || request.text.trim().is_empty() => {
            Err(ProjectRepositoryRefusal::RequestWithoutAnIdOrWords)
        }
        _ => Ok(()),
    }
}

/// Refuse a write over a file that no longer holds the bytes the caller last read, named by
/// `sha256_of_the_content_last_read`: other bytes, or no file at all.
fn refuse_a_file_changed_since_it_was_read(
    path: &ProjectRelativeFilePath,
    sha256_of_the_content_last_read: &str,
    bytes_on_disk_now: Option<&[u8]>,
) -> Result<(), ProjectRepositoryRefusal> {
    if !is_a_sha256_digest(sha256_of_the_content_last_read) {
        return Err(ProjectRepositoryRefusal::ExpectedSha256IsNotADigest(
            sha256_of_the_content_last_read.to_owned(),
        ));
    }
    let Some(bytes_on_disk_now) = bytes_on_disk_now else {
        return Err(ProjectRepositoryRefusal::ProjectFileRemovedSinceItWasRead(
            path.to_string(),
        ));
    };
    let sha256_on_disk_now = content_sha256_of(bytes_on_disk_now);
    if sha256_on_disk_now.eq_ignore_ascii_case(sha256_of_the_content_last_read) {
        return Ok(());
    }
    Err(ProjectRepositoryRefusal::ProjectFileChangedSinceItWasRead {
        path: path.to_string(),
        sha256_read: sha256_of_the_content_last_read.to_ascii_lowercase(),
        sha256_on_disk_now,
    })
}

/// `display_name` trimmed, refused when it shows nothing.
fn refuse_a_display_name_that_shows_nothing(
    display_name: String,
) -> Result<String, ProjectRepositoryRefusal> {
    let trimmed = display_name.trim();
    if trimmed.is_empty() {
        return Err(ProjectRepositoryRefusal::DisplayNameShowsNothing(
            display_name,
        ));
    }
    Ok(trimmed.to_owned())
}

/// One author's transactions an undo reverses and a redo reapplies, each newest last.
#[derive(Default)]
struct UndoAndRedoStacksOfOneAuthor {
    undoable: Vec<AppliedProjectTransaction>,
    redoable: Vec<AppliedProjectTransaction>,
}

impl UndoAndRedoStacksOfOneAuthor {
    /// Follow `applied`, the author's next transaction: an edit clears what could be redone.
    fn replay(&mut self, applied: AppliedProjectTransaction) {
        match applied.transaction.lineage() {
            ProjectTransactionLineage::NewEdit | ProjectTransactionLineage::TakingBack(_) => {
                self.redoable.clear();
                self.undoable.push(applied);
            }
            ProjectTransactionLineage::UndoOf(undone) => {
                if let Some(position) = self
                    .undoable
                    .iter()
                    .rposition(|held| held.transaction.transaction == undone)
                {
                    self.redoable.push(self.undoable.remove(position));
                }
            }
            ProjectTransactionLineage::RedoOf(redone) => {
                if let Some(position) = self
                    .redoable
                    .iter()
                    .rposition(|held| held.transaction.transaction == redone)
                {
                    self.redoable.remove(position);
                    self.undoable.push(applied);
                }
            }
            ProjectTransactionLineage::AcceptanceOf(_) => {}
        }
    }
}

/// Every author's stacks, in the order the authors first appear in history.
#[derive(Default)]
struct UndoAndRedoStacksOfEachAuthor {
    stacks: Vec<(ProjectTransactionAuthor, UndoAndRedoStacksOfOneAuthor)>,
}

impl UndoAndRedoStacksOfEachAuthor {
    /// Follow `applied`, history's next transaction.
    fn replay(&mut self, applied: AppliedProjectTransaction) {
        let author = &applied.transaction.author;
        let position = self
            .stacks
            .iter()
            .position(|(held, _)| held.is_the_author(author))
            .unwrap_or_else(|| {
                self.stacks
                    .push((author.clone(), UndoAndRedoStacksOfOneAuthor::default()));
                self.stacks.len() - 1
            });
        self.stacks[position].1.replay(applied);
    }

    /// The stacks of `author`, empty for one with no transaction.
    fn into_the_stacks_of(self, author: &ProjectTransactionAuthor) -> UndoAndRedoStacksOfOneAuthor {
        self.stacks
            .into_iter()
            .find(|(held, _)| held.is_the_author(author))
            .map(|(_, stacks)| stacks)
            .unwrap_or_default()
    }

    /// Each transaction the undo of a whole change took back, that undo itself neither undone
    /// nor taken back.
    fn each_transaction_taken_back(&self) -> HashSet<Uuid> {
        let undos_of_a_whole_change: HashMap<Uuid, &[Uuid]> = self
            .stacks
            .iter()
            .flat_map(|(_, stacks)| &stacks.undoable)
            .filter(|held| !held.transaction.takes_back.is_empty())
            .map(|held| {
                (
                    held.transaction.transaction,
                    held.transaction.takes_back.as_slice(),
                )
            })
            .collect();
        let mut taken_back: HashSet<Uuid> = HashSet::new();
        // A transaction only ever takes back earlier ones, so each pass settles one more level.
        loop {
            let now_taken_back: HashSet<Uuid> = undos_of_a_whole_change
                .iter()
                .filter(|(undo, _)| !taken_back.contains(*undo))
                .flat_map(|(_, taken_back)| taken_back.iter().copied())
                .collect();
            if now_taken_back == taken_back {
                return taken_back;
            }
            taken_back = now_taken_back;
        }
    }
}
