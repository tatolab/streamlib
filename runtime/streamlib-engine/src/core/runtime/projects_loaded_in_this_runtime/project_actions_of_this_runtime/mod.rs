// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The project actions a runtime takes for its owner: run a project's comp assets, each
//! loaded from its graph document and recorded under the id its project and comp asset
//! give it — failed when its document does not read or its load is refused; close and
//! remove a project; rename a comp; list what the runtime holds; and re-load the recorded comps
//! at start.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use parking_lot::Mutex;
use streamlib_consumer_rhi::runtime_unit_layout::sample_projects_directory_beside_the_lend;
use streamlib_project_repository::{
    CompDocumentsAnEditStaged, PROJECT_FILE_NAME, PROJECT_IMPORTS_DIRECTORY,
    PROJECT_RUNTIME_DIRECTORY, ProjectCompDocument, THIS_RUNTIME_VERSION, TatolabProjectFile,
    assets_a_nodes_input_values_reference, comp_assets_another_comp_of_the_project_places,
    every_asset_uuid_the_project_holds, every_sample_project_in, every_unrecorded_import_folder_in,
    graph_document_as_its_project_reads_it, project_comp_documents,
    record_the_project_updated_with_this_runtime, the_sample_project_named,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticKindOnTheWire, DiagnosticOnTheWire, DiagnosticPlaceOnTheWire, ListSamplesToolResult,
    ListSamplesToolResultSample, ProjectConditionOnTheWire, ProjectLoadOnTheWire,
};
use uuid::Uuid;

use crate::core::runtime::projects_and_their_venv::new_project_name_drawing::draw_new_project_directory_under_the_projects_root;
use crate::core::runtime::projects_and_their_venv::new_project_scaffold::{NewProjectScaffold, write_the_new_project_scaffold_into};
use crate::core::runtime::projects_and_their_venv::project_first_party_packages_moved_to_the_runtime_version::{FirstPartyPackageMove, move_the_projects_first_party_packages_to_the_runtime_version};
use crate::core::runtime::projects_and_their_venv::project_folder_moved_to_the_trash::{move_a_folder_to_the_trash, move_the_project_folder_to_the_trash};
use crate::core::runtime::projects_and_their_venv::project_node_code_a_load_describes::ProjectNodeCodeAsRead;
use crate::core::runtime::projects_loaded_in_this_runtime::each_projects_action_queue::{
    ProjectLifecycleAction, ProjectActionCancelOutcome, ProjectLifecycleActionKind, ProjectActionProgress,
    ProjectActionQueueOfEachProject, ProjectActionQueued, ProjectLifecycleActionState, ProjectLifecycleActionStep,
    ProjectActionVenvSyncReport, ProjectActionWorkingOnAComp, CompOfAProjectAction,
    a_project_action_not_held,
};
use crate::core::runtime::projects_and_their_venv::project_venv_made_with_the_runtime_unit_uv::{
    PackagesTheRuntimeUnitCarries, ProjectVenvNotMade,
    declare_what_the_runtime_unit_carries_in_the_project,
    lock_the_projects_python_requirements_with_the_runtime_unit_uv,
    fail_a_from_scratch_making_by_a_runtime_given_no_uv,
    make_the_declared_projects_venv_current_with_the_runtime_unit_uv,
    make_the_declared_projects_venv_from_scratch_with_the_runtime_unit_uv,
    refuse_a_project_directory_no_venv_is_made_in, the_projects_venv_interpreter,
};
use crate::core::runtime::runtime::{
    a_project_id_already_loaded_refusal, request_a_projects_shutdown_and_wait_until_it_has_ended,
    what_interrupted_a_load,
};
use crate::core::runtime::{
    CrashOfThePreviousRuntimeRun, HowThePreviousRuntimeRunEnded, LoadedProjectInThisRuntime,
    LoadedProjectTag, OptionsForLoadingOneProject, PendingProjectActionKind, Runner,
    ProjectEnvironment, ProjectFailureKind, ProjectLoadObservingInterrupts, ProjectLocation, ProjectRecord,
    ProjectRecordAsRead, ProjectRecordReadFailure, ProjectRecordsInTheStateDirectory,
    is_the_machines_shutdown_requested,
};
use crate::core::compiler::compiler_ops::cross_floor_check_in_the_projects_interpreter::warn_of_what_binds_the_project_to_one_floor;
use crate::core::context::{CaptureDeviceAccessPrompting, ProjectClockReading};
use crate::core::error::PrivacyGatedCaptureDevice;
use crate::core::graph::graph_snapshot::{
    GraphSnapshot, refuse_an_integer_literal_wider_than_64_bits,
};
use crate::core::graph::names_listed_for_a_refusal;
use crate::core::logging::{ProjectLogRouteEntry, ProjectLogRouteEntryEnteredOnThisThread};
use crate::core::{Error, Result};
use crate::core::runtime::projects_loaded_in_this_runtime::project_condition::{
    ProjectFailure, ProjectStartRefusal, the_condition_of_a_project,
    the_condition_while_an_action_works_on_it,
};
use crate::core::runtime::projects_loaded_in_this_runtime::live_graph_reconciled_to_a_graph_document::{
    LinksAReconcileMakes,
};

/// How a loaded project is held: recorded by the runtime, or living as long as
/// the process that hosts its library [`Runner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoadedProjectHolding {
    /// A project's load, recorded in the runtime's state directory and
    /// re-loaded at its start until its project is closed or removed.
    RecordedByTheRuntime,
    /// A project a library host loaded — the Rust `App`, or a [`Runner`] in a
    /// test — never recorded, and gone with its host process.
    LivesWithTheHostProcess,
}

impl std::fmt::Display for LoadedProjectHolding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::RecordedByTheRuntime => "recorded by the runtime",
            Self::LivesWithTheHostProcess => "living with its host process",
        })
    }
}

/// The project [`Runner::open_project`] or [`Runner::reload_project`] queues a load of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectOpenOrReloadRequest {
    /// The project whose every comp asset is loaded, by absolute path.
    pub project_directory: PathBuf,
    /// How the load brings the project to this runtime from nothing; `None` for a load that
    /// makes current only what changed.
    pub from_scratch: Option<ProjectLoadedFromScratch>,
}

/// A load that brings a project to this runtime from nothing: its first-party packages are
/// moved to this runtime's version whatever its history holds, its `.venv` is removed and made
/// again, every comp is loaded afresh, and the project is recorded updated with this
/// runtime's version. A runtime given no uv fails it with nothing of the project removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectLoadedFromScratch {
    /// Whether each folder under the project's `imports/` that its project file records no
    /// import in is moved to this machine's Trash first.
    pub removes_unrecorded_import_folders: bool,
}

/// The project [`Runner::create_project`] creates and queues a load of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateProjectRequest {
    /// Where the project is created, by absolute path; `None` draws an
    /// `<adjective>-<noun>` folder under `$HOME/tatolab-projects`.
    pub project_directory: Option<PathBuf>,
    /// The sample project the runtime unit carries to copy, by name; `None` renders the starter.
    pub sample: Option<String>,
}

/// The load [`Runner::create_project`] queued of the project it created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCreationQueued {
    /// The queued action's id, which [`Runner::describe_project_action`] follows.
    pub action_id: String,
    /// The project's directory, symlinks resolved.
    pub project_directory: PathBuf,
    /// The id of the project the new project's `comps/main.comp.json` loads as.
    pub project_id: String,
}

/// What a project action's load of a project reads and loads.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectCompsToReadAndLoad {
    /// The project, by absolute path.
    project_directory: PathBuf,
    /// The comp assets the load reads and loads; `None` reads every one the project holds.
    only_the_comp_assets: Option<BTreeSet<Uuid>>,
    /// Whether a comp it finds loaded is kept and its live graph reconciled to its graph
    /// document while the project's node code is as it was at the comp's load, but for files of
    /// shader nodes alone, whose nodes are replaced, rather than the whole comp.
    keeps_each_loaded_project_whose_node_code_is_unchanged: bool,
    /// How the load brings the project to this runtime from nothing, when it does.
    from_scratch: Option<ProjectLoadedFromScratch>,
}

/// Whether a comp a load loads starts, or is held from its document because it failed before
/// its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProjectStartAfterItsLoad {
    /// The comp is held loaded from its document, its graph there to read and edit, nothing
    /// running and nothing claimed, since it failed before its start.
    HeldFromItsDocument,
    /// The project starts.
    Starts,
}

impl ProjectStartAfterItsLoad {
    /// Held from its document when `held`, else started.
    fn held_when(held: bool) -> Self {
        if held {
            Self::HeldFromItsDocument
        } else {
            Self::Starts
        }
    }
}

/// A project as a load reads it: where it sits, its project file, and each comp asset's
/// graph document, read as it is on disk.
struct ProjectAsALoadReadsIt {
    /// The project's directory, symlinks resolved.
    project_directory: PathBuf,
    /// What its `tatolab-project.json` holds.
    project_file: TatolabProjectFile,
    /// The project's root graph document, which places each of its top-level comps and runs as
    /// the project's one graph; alone, since the project runs as one.
    comp_documents: Vec<ProjectCompDocument>,
    /// Each comp asset another comp of the project places, which runs only inside it.
    comp_assets_another_comp_places: BTreeSet<Uuid>,
    /// Every asset the project holds, by UUID, which a node's config may reference.
    asset_uuids_the_project_holds: BTreeSet<Uuid>,
}

impl ProjectAsALoadReadsIt {
    /// Read the project at `project_directory`, refused for a directory holding no project
    /// file or one that does not read.
    fn read(project_directory: &Path) -> Result<Self> {
        let project_directory = resolve_every_link_in(project_directory)
            .unwrap_or_else(|_| project_directory.to_path_buf());
        let refused = |refusal: streamlib_project_repository::ProjectRepositoryRefusal| {
            Error::Configuration(format!(
                "the project in {} was not loaded: {refusal}",
                project_directory.display()
            ))
        };
        let project_file =
            TatolabProjectFile::read_from_project_directory(&project_directory).map_err(refused)?;
        let mut comp_documents = project_comp_documents(&project_directory).map_err(refused)?;
        let comp_assets_another_comp_places =
            comp_assets_another_comp_of_the_project_places(&comp_documents);
        comp_documents.retain(|comp_document| {
            !comp_assets_another_comp_places
                .contains(&comp_document.comp_asset(project_file.project))
        });
        let comp_documents = vec![ProjectCompDocument::project_root(
            &project_file,
            &project_directory,
            &comp_documents,
        )];
        let asset_uuids_the_project_holds =
            every_asset_uuid_the_project_holds(&project_directory, project_file.project)
                .map_err(refused)?;
        Ok(Self {
            project_directory,
            project_file,
            comp_documents,
            comp_assets_another_comp_places,
            asset_uuids_the_project_holds,
        })
    }

    /// Where the comp `comp_document` holds lives.
    fn location_of(&self, comp_document: &ProjectCompDocument) -> ProjectLocation {
        ProjectLocation {
            project_directory: self.project_directory.clone(),
            project: self.project_file.project,
            comp_asset: comp_document.comp_asset(self.project_file.project),
        }
    }

    /// The comp asset whose document is `comp_document`, read: its location, name and
    /// graph, or why the document gives none.
    /// The UUID of each comp asset whose graph document the project holds.
    fn comp_assets(&self) -> Vec<Uuid> {
        self.comp_documents
            .iter()
            .map(|comp_document| comp_document.comp_asset(self.project_file.project))
            .collect()
    }

    fn comp_asset_read_from(&self, comp_document: &ProjectCompDocument) -> CompAssetRead {
        CompAssetRead {
            project_location: self.location_of(comp_document),
            comp_name: comp_document.comp_name().to_string(),
            display_name: comp_document.display_name(),
            graph_or_why_none: the_graph_a_comp_document_holds(
                &self.project_directory,
                comp_document,
                &self.asset_uuids_the_project_holds,
            ),
        }
    }
}

/// One comp asset a load read: where it lives, its name, and the graph its document holds
/// or why it holds none.
struct CompAssetRead {
    project_location: ProjectLocation,
    comp_name: String,
    display_name: String,
    graph_or_why_none: std::result::Result<GraphSnapshot, String>,
}

/// The graph `comp_document` holds, or why it holds none: it does not read, it names no
/// comp asset, or it does not load as a graph.
fn the_graph_a_comp_document_holds(
    project_directory: &Path,
    comp_document: &ProjectCompDocument,
    asset_uuids_the_project_holds: &BTreeSet<Uuid>,
) -> std::result::Result<GraphSnapshot, String> {
    let why_it_holds_no_graph =
        |why: String| format!("its graph document `{}` {why}", comp_document.path);
    // An open project's root holds no graph of its own: a comp it places that holds none is
    // named by its own document.
    if comp_document.is_the_project_root()
        && let Ok(project) = comp_document.asset_written_in_it()
        && let Ok(comps) =
            streamlib_project_repository::the_top_level_comp_documents(project_directory, project)
    {
        let (comps, _comps_that_do_not_read) =
            streamlib_project_repository::the_top_level_comps_that_read(project_directory, &comps);
        let mut graph_of_each_comp = Vec::with_capacity(comps.len());
        for comp in comps.iter().copied() {
            graph_of_each_comp.push(Ok(the_graph_a_comp_document_holds(
                project_directory,
                comp,
                asset_uuids_the_project_holds,
            )?));
        }
        // Two comps holding one node UUID are named by their own documents.
        project_runs::refuse_comps_whose_graph_documents_share_a_node_uuid(
            project_directory,
            comps.iter().copied().zip(&graph_of_each_comp),
        )
        .map_err(|refusal| refusal.to_string())?;
    }
    let bytes = comp_document
        .bytes
        .as_ref()
        .map_err(|not_read| why_it_holds_no_graph(format!("does not read: {not_read}")))?;
    comp_document
        .asset_written_in_it()
        .map_err(|why| why_it_holds_no_graph(format!("names no comp asset: {why}")))?;
    let document_text = std::str::from_utf8(bytes)
        .map_err(|not_utf8| why_it_holds_no_graph(format!("is not UTF-8: {not_utf8}")))?;
    refuse_an_integer_literal_wider_than_64_bits(document_text)
        .map_err(|too_wide| why_it_holds_no_graph(format!("does not load: {too_wide}")))?;
    let document: serde_json::Value = serde_json::from_str(document_text)
        .map_err(|not_parsed| why_it_holds_no_graph(format!("does not parse: {not_parsed}")))?;
    let document = graph_document_as_its_project_reads_it(
        project_directory,
        &document,
        &CompDocumentsAnEditStaged::default(),
    )
    .map_err(|not_resolved| {
        why_it_holds_no_graph(format!(
            "holds a comp fragment that does not load: {not_resolved}"
        ))
    })?;
    let graph = GraphSnapshot::from_graph_document(document)
        .map_err(|not_a_graph| why_it_holds_no_graph(format!("does not load: {not_a_graph}")))?;
    let nodes_at_every_level = graph.nodes_at_every_level();
    let nodes_holding_no_uuid: Vec<String> = nodes_at_every_level
        .iter()
        .filter(|(_, node)| node.id.is_none())
        .map(|(node_path, _)| format!("`{node_path}`"))
        .collect();
    if !nodes_holding_no_uuid.is_empty() {
        return Err(why_it_holds_no_graph(format!(
            "holds no UUID as the `id` of {}; the runtime writes every node's UUID, so a node \
             without one was written outside the runtime",
            nodes_holding_no_uuid.join(", ")
        )));
    }
    for (node_path, node) in &nodes_at_every_level {
        if let Some(asset) = assets_a_nodes_input_values_reference(&node.input_values)
            .into_iter()
            .find(|asset| !asset_uuids_the_project_holds.contains(asset))
        {
            return Err(why_it_holds_no_graph(format!(
                "has node `{node_path}` whose input values reference the asset {asset}, which \
                 the project does not hold"
            )));
        }
    }
    Ok(graph)
}

/// Every UUID the graph documents of the project in `project_directory` name, each placed
/// comp's held nodes among them under the UUIDs their placements give them, a superset of the
/// node UUIDs they hold; `None` when a document does not read or resolve, since a node it holds
/// is unknown.
fn every_node_uuid_the_graph_documents_of_the_project_hold(
    project_directory: &Path,
) -> Option<std::collections::HashSet<Uuid>> {
    fn every_uuid_named_in(json: &serde_json::Value, uuids: &mut std::collections::HashSet<Uuid>) {
        match json {
            serde_json::Value::String(text) => {
                if let Ok(uuid) = text.parse::<Uuid>() {
                    uuids.insert(uuid);
                }
            }
            serde_json::Value::Array(items) => items
                .iter()
                .for_each(|item| every_uuid_named_in(item, uuids)),
            serde_json::Value::Object(fields) => fields
                .values()
                .for_each(|field| every_uuid_named_in(field, uuids)),
            _ => {}
        }
    }
    let mut uuids = std::collections::HashSet::new();
    for comp_document in project_comp_documents(project_directory).ok()? {
        let bytes = comp_document.bytes.ok()?;
        let document: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        let with_each_placed_comp_resolved =
            streamlib_project_repository::graph_document_as_its_project_reads_it(
                project_directory,
                &document,
                &CompDocumentsAnEditStaged::default(),
            )
            .ok()?;
        every_uuid_named_in(&with_each_placed_comp_resolved, &mut uuids);
    }
    Some(uuids)
}

/// The project file of the comp at `location` and the graph document holding its comp
/// asset, or why its project or document is not where it was recorded.
fn the_graph_document_of_the_comp_at(
    location: &ProjectLocation,
) -> std::result::Result<(TatolabProjectFile, ProjectCompDocument), String> {
    let project_directory = &location.project_directory;
    let project_file = TatolabProjectFile::read_from_project_directory(project_directory)
        .map_err(|refusal| format!("its project is not where it was recorded: {refusal}"))?;
    if project_file.project != location.project {
        return Err(format!(
            "{} holds the project {} now, not the project {} it was recorded from",
            project_directory.display(),
            project_file.project,
            location.project
        ));
    }
    let comp_documents = project_comp_documents(project_directory)
        .map_err(|refusal| format!("its project's graph documents do not read: {refusal}"))?;
    if location.comp_asset == project_file.project {
        let top_level = streamlib_project_repository::the_top_level_ones_of(
            comp_documents,
            project_file.project,
        );
        let root = ProjectCompDocument::project_root(&project_file, project_directory, &top_level);
        return Ok((project_file, root));
    }
    let comp_document = comp_documents
        .into_iter()
        .find(|comp_document| comp_document.comp_asset(project_file.project) == location.comp_asset)
        .ok_or_else(|| {
            format!(
                "no graph document in {} holds its comp asset {} any more",
                project_directory.display(),
                location.comp_asset
            )
        })?;
    Ok((project_file, comp_document))
}

/// The graph document of the comp at `location` as its project holds it on disk now, as the
/// JSON a reconcile of its live graph takes, or why it does not read.
pub(in crate::core::runtime) fn the_graph_document_json_of_the_comp_at(
    location: &ProjectLocation,
) -> std::result::Result<serde_json::Value, String> {
    let (_, comp_document) = the_graph_document_of_the_comp_at(location)?;
    let bytes = comp_document
        .bytes
        .as_ref()
        .map_err(|why| format!("its graph document does not read: {why}"))?;
    serde_json::from_slice(bytes).map_err(|why| format!("its graph document is not JSON: {why}"))
}

/// The name the comp at `location` is shown under, read from its graph document; its
/// `project_id` while the document does not read.
fn the_display_name_of_the_comp_at(location: &ProjectLocation, project_id: &str) -> String {
    the_graph_document_of_the_comp_at(location).map_or_else(
        |_| project_id.to_owned(),
        |(_, comp_document)| comp_document.display_name(),
    )
}

/// What a load of a project did: each comp it loaded and started, or
/// recorded failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectRunOutcome {
    /// The project the run was given.
    pub project_directory: PathBuf,
    /// Each project the run loaded or recorded failed.
    pub projects: Vec<ProjectLoadedOrFailedByARun>,
}

/// One comp a load of a project loaded, started or held from its document, or recorded failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectLoadedOrFailedByARun {
    /// The project's id, computed from its location.
    pub project_id: String,
    /// The label the project is shown under.
    pub display_name: String,
    /// Where the project's code lives.
    pub project_location: ProjectLocation,
    /// Whether it runs, or why it is failed.
    pub state: ProjectStateAfterItsRun,
    /// Whether the run replaced the recorded comp of the same location.
    pub replaced_a_recorded_comp: bool,
}

impl ProjectLoadedOrFailedByARun {
    /// The project `record` records, in `state`.
    fn of_the_record(
        record: ProjectRecord,
        display_name: String,
        state: ProjectStateAfterItsRun,
        replaced_a_recorded_comp: bool,
    ) -> Self {
        Self {
            project_id: record.project_id,
            display_name,
            project_location: record.location,
            state,
            replaced_a_recorded_comp,
        }
    }
}

/// Whether a comp a load of a project took in runs, or why it is failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProjectStateAfterItsRun {
    /// Loaded and started.
    Running {
        /// The tag of this load of it, which its `logs` pages name.
        project_tag: LoadedProjectTag,
        /// How many nodes the loaded graph holds.
        node_count: usize,
    },
    /// Loaded and held from its document, its graph there to read and edit, since it failed
    /// before its start.
    HeldFromItsDocument {
        /// The tag of this load of it, which its `logs` pages name.
        project_tag: LoadedProjectTag,
        /// How many nodes the loaded graph holds.
        node_count: usize,
    },
    /// Recorded failed: its code gave no graph, or its load or start was refused, and it is
    /// not loaded; or its node code did not describe a type its graph names, and it is held
    /// from its document, that type's nodes held as placeholders.
    Failed {
        /// Why — a traceback, or the refusal.
        failed_because: String,
    },
}

/// The state one comp of [`Runner::list_open_projects`] is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpenProjectListingState {
    /// Loaded and running; or recorded, neither closed nor failed, and re-loaded at the
    /// runtime's next start.
    Running,
    /// Its project is closed: not loaded, and left unloaded across restarts until
    /// `open_project`.
    Closed,
    /// Its code, its venv, its load or its start failed: held from its document when that reads,
    /// its graph there to read and edit, until the runtime starts it again by itself or a
    /// `reload_project` retries it; or it kept crashing the runtime, and is held at a start with none of its node code
    /// read; or it was recorded by an earlier runtime, and is never loaded.
    Failed,
    /// A project action queued or running loads it.
    Preparing,
    /// A project action queued or running unloads it: its project's close, removal or delete.
    Closing,
}

impl OpenProjectListingState {
    /// The state as a listing spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Closed => "closed",
            Self::Failed => "failed",
            Self::Preparing => "preparing",
            Self::Closing => "closing",
        }
    }
}

impl std::fmt::Display for OpenProjectListingState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One comp the runtime holds, as [`Runner::list_open_projects`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenProjectListing {
    /// The project's id.
    pub project_id: String,
    /// The label the project is shown under.
    pub display_name: String,
    /// The project and comp asset the project is; `None` for a record an earlier runtime
    /// wrote.
    pub project_location: Option<ProjectLocation>,
    /// Whether it is running, failed or closed.
    pub state: OpenProjectListingState,
    /// How many nodes its loaded graph holds; `None` when it is not loaded.
    pub node_count: Option<usize>,
    /// Why it is failed; `None` when it is not.
    pub failed_because: Option<String>,
    /// Its load and health apart, with each diagnostic behind its health.
    pub condition: ProjectConditionOnTheWire,
    /// Each capture device a node of the loaded project refused because nobody
    /// had asked the user for its access; a close and open of its project asks. Empty
    /// when it is not loaded.
    pub capture_devices_whose_access_was_never_asked_for: Vec<PrivacyGatedCaptureDevice>,
    /// The project action working on it while one is queued or running.
    pub project_action_under_way: Option<ProjectActionWorkingOnAComp>,
    /// Whether its project time is held, loaded or as its record keeps it.
    pub project_time_held: bool,
}

/// How many of the runtime's crashes in a row a recorded project is implicated
/// in before it is failed.
pub const RUNTIME_CRASHES_IN_A_ROW_THAT_FAIL_A_PROJECT: u32 = 2;

/// What the re-load of a project's records at the start
/// did with one record; a project it left unloaded because it is closed,
/// removed or already loaded is not reported.
#[derive(Debug)]
pub enum ProjectReloadAtTheStart {
    /// The recorded project loaded and started.
    Reloaded {
        /// The project's id.
        project_id: String,
    },
    /// The recorded comp, failed, loaded and held from its document: by its recorded
    /// failure, or its node code not describing a type its graph names.
    HeldFromItsDocument {
        /// The project's id.
        project_id: String,
    },
    /// The recorded project is failed, so it was skipped.
    SkippedAsFailed {
        /// The project's id.
        project_id: String,
        /// Why it is failed.
        failed_because: String,
    },
    /// The recorded project did not re-load, and is recorded failed for it —
    /// unless the refusal was the engine's own, or a machine shutdown
    /// abandoned the re-load, when it is re-loaded at the next start.
    NotReloaded {
        /// The project's id.
        project_id: String,
        /// Why it did not re-load.
        refusal: Error,
    },
    /// A record that could not be read, left in place.
    RecordUnreadable(ProjectRecordReadFailure),
}

/// Where a runtime records its projects, and the lock that lets one project
/// action run at a time.
#[derive(Default)]
pub(crate) struct ProjectActionsOfTheEngine {
    project_records: OnceLock<Arc<ProjectRecordsInTheStateDirectory>>,
    /// Held across an action's check, load and record, and across the re-load
    /// at the runtime's start of one record, its venv made included — never
    /// across a load's venv or compile.
    one_project_action_at_a_time: Mutex<()>,
    /// Each project's serial queue of project actions, and the actions held.
    pub(in crate::core::runtime) project_action_queue_of_each_project:
        ProjectActionQueueOfEachProject,
    /// The node code each comp a project's load loaded was described from, by comp id.
    node_code_each_loaded_project_was_described_from: Mutex<HashMap<String, ProjectNodeCodeAsRead>>,
}

/// One comp a project action loads, recorded by the runtime under its id: its display name
/// and location, the graph its document holds, where its interpreters start, and whether its
/// capture devices may ask the user.
#[derive(Clone)]
struct OneCompAProjectActionLoads<'load> {
    project_id: &'load str,
    display_name: &'load str,
    project_location: &'load ProjectLocation,
    graph: &'load GraphSnapshot,
    project_environment: ProjectEnvironment,
    capture_device_access_prompting: CaptureDeviceAccessPrompting,
    /// Why none of the project's node code is read, every node held as written.
    why_none_of_its_node_code_is_read: Option<String>,
    /// Whether its project time is held.
    project_time_held: bool,
    /// Abandons the load once it reports true.
    is_interrupted: &'load dyn Fn() -> bool,
}

impl<'load> OneCompAProjectActionLoads<'load> {
    /// The comp `record` records, shown as `display_name`, with the graph `graph` its
    /// document holds, its load abandoned by a machine shutdown request.
    fn recorded_by(
        record: &'load ProjectRecord,
        display_name: &'load str,
        graph: &'load GraphSnapshot,
    ) -> Self {
        Self {
            project_id: &record.project_id,
            display_name,
            project_location: &record.location,
            graph,
            project_environment: record.project_environment(),
            capture_device_access_prompting: CaptureDeviceAccessPrompting::MayAskTheUser,
            why_none_of_its_node_code_is_read: None,
            project_time_held: record.project_time_held,
            is_interrupted: &is_the_machines_shutdown_requested,
        }
    }

    /// The same load, reading none of the project's node code for `why_none_of_it_is_read`.
    fn reading_none_of_its_node_code(self, why_none_of_it_is_read: Option<String>) -> Self {
        Self {
            why_none_of_its_node_code_is_read: why_none_of_it_is_read,
            ..self
        }
    }

    /// The same load, its capture devices asking the user as
    /// `capture_device_access_prompting` says.
    fn with_capture_device_access_prompting(
        self,
        capture_device_access_prompting: CaptureDeviceAccessPrompting,
    ) -> Self {
        Self {
            capture_device_access_prompting,
            ..self
        }
    }

    /// The same load, abandoned once `is_interrupted` reports true.
    fn abandoned_once(self, is_interrupted: &'load dyn Fn() -> bool) -> Self {
        Self {
            is_interrupted,
            ..self
        }
    }
}

/// Why `project_directory` is no project a load takes in — it does not
/// exist, or holds no `tatolab-project.json` — or `None` when it is one.
fn why_a_directory_is_no_project(project_directory: &Path) -> Option<String> {
    if !project_directory.is_dir() {
        return Some(format!(
            "the project directory {} does not exist",
            project_directory.display()
        ));
    }
    if !project_directory.join(PROJECT_FILE_NAME).is_file() {
        return Some(format!(
            "{} is not a project: it holds no {}",
            project_directory.display(),
            PROJECT_FILE_NAME
        ));
    }
    None
}

/// Whether the project at `recorded_location`'s directory is another copy of the project at
/// `project_directory`: a directory besides it whose project file names the same project.
fn another_copy_of_the_project_holds(
    recorded_location: &ProjectLocation,
    project_directory: &Path,
) -> bool {
    !the_same_directory(&recorded_location.project_directory, project_directory)
        && TatolabProjectFile::read_from_project_directory(&recorded_location.project_directory)
            .is_ok_and(|project_file| project_file.project == recorded_location.project)
}

/// `project_directory` with its symlinks resolved, refused when it is not absolute.
fn the_absolute_project_directory_resolved(project_directory: &Path) -> Result<PathBuf> {
    if !project_directory.is_absolute() {
        return Err(Error::Configuration(format!(
            "`project_directory` must be an absolute path; got `{}`",
            project_directory.display()
        )));
    }
    Ok(
        resolve_every_link_in(project_directory)
            .unwrap_or_else(|_| project_directory.to_path_buf()),
    )
}

/// Whether `first` and `second` name one directory, symlinks resolved; spelled
/// alike when either cannot be resolved.
fn the_same_directory(first: &Path, second: &Path) -> bool {
    let (first, second) = both_through_their_links_or_as_spelled(first, second);
    first == second
}

/// Whether `inner` is the directory `outer` or one inside it, symlinks resolved; as spelled when
/// either cannot be resolved.
fn is_in_the_directory(inner: &Path, outer: &Path) -> bool {
    let (inner, outer) = both_through_their_links_or_as_spelled(inner, outer);
    inner.starts_with(outer)
}

fn both_through_their_links_or_as_spelled(first: &Path, second: &Path) -> (PathBuf, PathBuf) {
    match (resolve_every_link_in(first), resolve_every_link_in(second)) {
        (Ok(first), Ok(second)) => (first, second),
        _ => (first.to_path_buf(), second.to_path_buf()),
    }
}

/// Record the project `project_record` records failed for `failure`; a record not written is
/// logged.
fn record_a_comp_held_from_its_document_failed(
    project_records: &ProjectRecordsInTheStateDirectory,
    project_record: &mut ProjectRecord,
    failure: ProjectFailure,
) -> Result<ProjectStateAfterItsRun> {
    let failed_because = failure.words.clone();
    project_record.record_the_failure(failure);
    if let Err(not_written) = project_records
        .write_the_record_a_load_made(project_record.clone())
        .map(|written| *project_record = written)
    {
        tracing::error!(
            "the project `{}` did not load, and was not recorded failed: {not_written}",
            project_record.project_id
        );
    }
    Ok(ProjectStateAfterItsRun::Failed { failed_because })
}

/// Refuse a close of `project_id`, whose record is `record`, once a removal of
/// its project is queued.
fn refuse_a_comp_whose_project_removal_is_queued(
    project_id: &str,
    record: &ProjectRecord,
) -> Result<()> {
    if record
        .pending_project_actions
        .iter()
        .any(|pending| pending.kind == PendingProjectActionKind::Remove)
    {
        return Err(Error::Runtime(format!(
            "the project `{project_id}` is being removed with its project, so it is not \
             closed"
        )));
    }
    Ok(())
}

/// Hold `project`, whose start was refused, from its document with its graph kept to read and
/// edit; unloaded instead while the machine shuts down, or when its graph is not put back.
fn hold_a_comp_whose_start_was_refused_from_its_document(
    loaded_project: &Arc<LoadedProjectInThisRuntime>,
) {
    if is_the_machines_shutdown_requested() {
        unload_a_project_an_action_took_back(loaded_project, "its start was refused");
        return;
    }
    if let Err(not_held) = loaded_project.end_its_run_holding_the_graph() {
        loaded_project.log_route().run_entered(|| {
            tracing::warn!(
                "the project `{}` was not held from its document after its refused start: \
                 {not_held}",
                loaded_project.project_id()
            )
        });
        unload_a_project_an_action_took_back(loaded_project, "its start was refused");
    }
}

fn unload_a_project_an_action_took_back(
    loaded_project: &Arc<LoadedProjectInThisRuntime>,
    reason: &str,
) {
    request_a_projects_shutdown_and_wait_until_it_has_ended(loaded_project, reason);
    if let Err(failing_end) = loaded_project.how_this_project_ended_as_a_waiter_reports_it() {
        loaded_project.log_route().run_entered(|| {
            tracing::warn!(
                "the project `{}` was unloaded because {reason}, and its end reported: \
                 {failing_end}",
                loaded_project.project_id()
            )
        });
    }
}

/// Refuse the cancel of the running project action `running` when it unloads
/// its projects: a close, removal or delete that has begun cannot be cut short.
fn refuse_the_cancel_of_a_running_unload(running: &ProjectLifecycleAction) -> Result<()> {
    if running.kind.unloads_its_comps() {
        return Err(Error::Configuration(format!(
            "the project action `{}` is a running {}, which has begun unloading its projects and \
             cannot be cut short; it ends done",
            running.action_id,
            running.kind.as_str()
        )));
    }
    Ok(())
}

mod performance_recording_actions;
mod project_action_queue;
mod project_clock_actions;
mod project_lifecycle_actions;
mod project_records;
mod project_removal_actions;
mod project_runs;
mod project_time_actions;
mod project_venv_actions;
mod projects_to_read_or_edit;
mod recorded_project_reload;
mod refused_starts_made_again;

pub use projects_to_read_or_edit::ProjectsToReadOrEdit;

#[cfg(test)]
mod tests;
