// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

/// What [`Runner::remove_one_project`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectRemoveOutcome {
    /// The project's id.
    pub project_id: String,
    /// Whether the project was loaded and is now unloaded.
    pub unloaded: bool,
    /// Whether the project was recorded and its record is now gone.
    pub forgotten: bool,
}

impl Runner {
    /// Compile and load `request` on this thread, as a project action's load
    /// does, with no action queued and a machine shutdown its interrupt.
    fn load_the_project_off_its_queue(
        &self,
        request: ProjectCompsToReadAndLoad,
    ) -> Result<ProjectRunOutcome> {
        self.run_the_project_reporting_to(request, None, &is_the_machines_shutdown_requested)
    }

    /// Forget the record of the project whose id is `project_id` — one an earlier
    /// runtime wrote included — then unload it if it is loaded. Refused when the
    /// runtime holds no project of that id.
    fn remove_one_project(&self, project_id: &str) -> Result<ProjectRemoveOutcome> {
        let _one_project_action_at_a_time =
            self.project_actions.one_project_action_at_a_time.lock();
        let loaded = self.loaded_project_of_the_id_when_loaded(project_id);
        let forgotten = match self.project_records() {
            Some(project_records) => project_records.remove(project_id)?,
            None => false,
        };
        if loaded.is_none() && !forgotten {
            return Err(self.a_project_this_runtime_does_not_hold(project_id));
        }
        if let Some(loaded) = &loaded {
            unload_a_project_an_action_took_back(loaded, "its owner removed it");
        }
        Ok(ProjectRemoveOutcome {
            project_id: project_id.to_string(),
            unloaded: loaded.is_some(),
            forgotten,
        })
    }

    /// Re-load every recorded comp not closed on this thread, as each project's
    /// re-load at the start does.
    fn reload_every_recorded_project_not_closed_at_once(&self) -> Vec<ProjectReloadAtTheStart> {
        let Some(project_records) = self.project_records() else {
            return Vec::new();
        };
        self.reload_each_recorded_project_listed(
            project_records,
            project_records.read_every(),
            &is_the_machines_shutdown_requested,
        )
    }
}

use crate::core::test_support::{
    MOCK_REFUSAL_OF_AN_ACCESS_NOBODY_ASKED_FOR, MockOutputOnlyNode,
    MockSourceRefusingAnAccessNobodyAskedFor, a_temporary_directory_at_owner_only_mode,
    ensure_test_mocks_registered, write_an_executable_script_from_a_child_process,
};

use crate::core::runtime::RuntimeStatus;
use serial_test::serial;
use streamlib_runtime_client_contract::local_api_wire_contract::ProjectHealthOnTheWire;

use std::collections::BTreeMap;

use std::time::{Duration, Instant};

use streamlib_node_schema::NodeClassImportPath;

use streamlib_runtime_client_contract::owner_only_directory;

const LEND_DIRECTORY_FOR_TEST: &str = "/opt/tatolab/lib/tatolab/lend";

/// A runner handed a lend directory, recording its projects in
/// `projects_directory` when one is given.
fn a_runner_recording_its_projects_in(projects_directory: Option<&Path>) -> Arc<Runner> {
    ensure_test_mocks_registered();
    let runner = Runner::new().expect("the runner builds");
    runner
        .set_node_interpreter_lend_directory(PathBuf::from(LEND_DIRECTORY_FOR_TEST))
        .expect("the lend directory is handed over");
    if let Some(projects_directory) = projects_directory {
        runner
            .record_projects_in_the_state_directory(projects_directory)
            .expect("the runner records its projects there");
    }
    runner
}

/// The graph a comp named `comp_name` holds: one node, `source`, with the output
/// ports `out1` and `out2`.
fn the_graph_of_a_comp_named(comp_name: &str) -> serde_json::Value {
    serde_json::json!({
        "project_id": comp_name,
        "nodes": [{
            "name": "source",
            "type": MockOutputOnlyNode::Node::node_class_import_path().as_str(),
        }],
        "links": [],
    })
}

/// The graph of a comp named `comp_name` holding a described source and a node of a
/// type no module provides.
fn the_graph_of_a_comp_naming_a_type_not_described(comp_name: &str) -> serde_json::Value {
    let mut graph = the_graph_of_a_comp_named(comp_name);
    let source = graph["nodes"][0].clone();
    graph["nodes"] = serde_json::json!([source, {
        "name": "absent",
        "type": "tatolab.absent:AbsentNodeType",
        "input_values": {"strength": 3},
    }]);
    graph
}

/// How a stub `.venv/bin/python` answers the runtime's probe of whether the interpreter
/// runs, `-I -c ""`: it exits 0.
const STUB_VENV_INTERPRETER_ANSWERING_THE_PROBE: &str = "#!/bin/sh\nexit 0\n";

/// The name every test project's `tatolab-project.json` gives it.
const TEST_PROJECT_NAME: &str = "rig";

/// A temporary directory spelled as the runtime keys a project, symlinks resolved:
/// macOS's temporary directory sits under `/var`, a link to `/private/var`.
fn resolved_temporary_directory(temporary_directory: &tempfile::TempDir) -> PathBuf {
    resolve_every_link_in(temporary_directory.path()).expect("a resolvable temporary directory")
}

/// A project of its own UUID whose comps are the graph documents under `comps/`, and
/// whose `.venv/bin/python` is a shell script that answers the runtime's probe.
struct ProjectWithGraphDocuments {
    project_directory: PathBuf,
    project: Uuid,
    _directory_removed_on_drop: Arc<tempfile::TempDir>,
}

impl ProjectWithGraphDocuments {
    /// A project with a venv holding one graph document, `graph`'s, named after its
    /// `project`.
    fn holding(graph: serde_json::Value) -> Self {
        let project = Self::with_no_venv().given_a_venv();
        project.write_the_graph_document(graph);
        project
    }

    /// A project with no venv and no graph document.
    fn with_no_venv() -> Self {
        let temporary_directory =
            a_temporary_directory_at_owner_only_mode().expect("a project directory");
        Self::of_the_project_at(
            resolved_temporary_directory(&temporary_directory),
            Uuid::new_v4(),
            Arc::new(temporary_directory),
        )
    }

    fn of_the_project_at(
        project_directory: PathBuf,
        project: Uuid,
        directory_removed_on_drop: Arc<tempfile::TempDir>,
    ) -> Self {
        owner_only_directory::create_an_owner_only_directory_and_its_missing_parents(
            &project_directory,
        )
        .expect("the project directory");
        std::fs::write(
            project_directory.join("pyproject.toml"),
            "[project]\nname = \"project\"\n",
        )
        .expect("the project's pyproject.toml");
        let project_file = TatolabProjectFile {
            project,
            name: TEST_PROJECT_NAME.to_string(),
            description: None,
            cover: None,
            created_with_runtime: None,
            dependencies: Vec::new(),
            node_type_groups: Default::default(),
            ocio: None,
            clock: None,
            graphics_frames_in_flight: None,
            external_control_bindings: Vec::new(),
        };
        std::fs::write(
            project_directory.join(PROJECT_FILE_NAME),
            project_file
                .canonical_bytes()
                .expect("the project file serializes"),
        )
        .expect("the project's tatolab-project.json");
        Self {
            project_directory,
            project,
            _directory_removed_on_drop: directory_removed_on_drop,
        }
    }

    /// A second checkout of this project — its project UUID — at another directory,
    /// with a venv and no graph document.
    fn another_copy(&self) -> Self {
        let temporary_directory =
            a_temporary_directory_at_owner_only_mode().expect("a project directory");
        Self::of_the_project_at(
            resolved_temporary_directory(&temporary_directory),
            self.project,
            Arc::new(temporary_directory),
        )
        .given_a_venv()
    }

    /// Two projects with no venv whose comp `comp_name` computes to one comp id:
    /// project UUIDs drawn until their hashes' six hex digits collide.
    fn two_with_no_venv_whose_ids_collide(comp_name: &str) -> (Self, Self) {
        let parent =
            Arc::new(a_temporary_directory_at_owner_only_mode().expect("a parent directory"));
        let resolved_parent = resolved_temporary_directory(&parent);
        let mut project_by_project_id = std::collections::HashMap::new();
        let (first, second) = std::iter::repeat_with(Uuid::new_v4)
            .find_map(|project| {
                let _ = comp_name;
                let project_id = ProjectLocation {
                    project_directory: PathBuf::new(),
                    project,
                    comp_asset: project,
                }
                .project_id_named(
                    TEST_PROJECT_NAME,
                    streamlib_project_repository::PROJECT_ROOT_GRAPH_DOCUMENT_PATH
                        .trim_end_matches(".comp.json"),
                );
                project_by_project_id
                    .insert(project_id, project)
                    .map(|colliding| (colliding, project))
            })
            .expect("two projects whose ids collide");
        let project_at = |project: Uuid| {
            Self::of_the_project_at(
                resolved_parent.join(project.to_string()),
                project,
                Arc::clone(&parent),
            )
        };
        (project_at(first), project_at(second))
    }

    /// This project, given a venv whose interpreter answers the runtime's probe.
    fn given_a_venv(self) -> Self {
        owner_only_directory::create_an_owner_only_directory_and_its_missing_parents(
            self.interpreter()
                .parent()
                .expect("the interpreter's directory"),
        )
        .expect("the interpreter's directory is made");
        std::fs::write(self.path().join(".venv").join("pyvenv.cfg"), "")
            .expect("the venv's config");
        write_an_executable_script_from_a_child_process(
            &self.interpreter(),
            STUB_VENV_INTERPRETER_ANSWERING_THE_PROBE,
        );
        crate::core::runtime::projects_and_their_venv::project_venv_made_with_the_runtime_unit_uv::record_the_venv_synced_with_what_the_project_holds_now(
            self.path(),
            &PackagesTheRuntimeUnitCarries::beside_the_lend(self.path()),
        )
        .expect("the venv's sync stamp");
        self
    }

    fn path(&self) -> &Path {
        &self.project_directory
    }

    fn interpreter(&self) -> PathBuf {
        crate::core::runtime::the_projects_venv_interpreter(self.path())
    }

    fn project_environment(&self) -> ProjectEnvironment {
        ProjectEnvironment {
            project_directory: self.path().to_path_buf(),
            interpreter: self.interpreter(),
        }
    }

    /// The comp asset UUID the comp `comp_name` of the project `project` is given.
    fn the_comp_asset_in(project: Uuid, comp_name: &str) -> Uuid {
        Uuid::new_v5(&project, comp_name.as_bytes())
    }

    /// The comp asset UUID of this project's comp `comp_name`.
    fn comp_asset_of(&self, comp_name: &str) -> Uuid {
        Self::the_comp_asset_in(self.project, comp_name)
    }

    /// Where this project's graph document of the comp `comp_name` sits.
    fn graph_document_path_of(&self, comp_name: &str) -> PathBuf {
        self.path()
            .join("comps")
            .join(format!("{comp_name}.comp.json"))
    }

    /// Where this project runs, the comp `_comp_name` among the comps it runs as one unit.
    fn location_of(&self, _comp_name: &str) -> ProjectLocation {
        ProjectLocation {
            project_directory: self.path().to_path_buf(),
            project: self.project,
            comp_asset: self.project,
        }
    }

    /// The id a first run records this project under, the comp `comp_name` running in it.
    fn project_id_of(&self, comp_name: &str) -> String {
        self.location_of(comp_name).project_id_named(
            TEST_PROJECT_NAME,
            streamlib_project_repository::PROJECT_ROOT_GRAPH_DOCUMENT_PATH
                .trim_end_matches(".comp.json"),
        )
    }

    /// Write `graph` as the graph document of the comp its `project_id` names, holding that
    /// comp's asset UUID and, as the runtime writes one, a UUID for each node holding
    /// none, the same one for a node of one name in every write.
    fn write_the_graph_document(&self, graph: serde_json::Value) {
        let mut document = graph;
        let comp_name = document
            .as_object_mut()
            .and_then(|document| document.remove("project_id"))
            .and_then(|comp| comp.as_str().map(str::to_owned))
            .unwrap_or_else(|| "main".to_owned());
        let comp_asset = self.comp_asset_of(&comp_name);
        if let Some(nodes) = document["nodes"].as_array_mut() {
            for node in nodes {
                if node.get("id").is_none() {
                    let node_name = node["name"].as_str().unwrap_or_default().to_string();
                    node["id"] = serde_json::json!(
                        Uuid::new_v5(&comp_asset, node_name.as_bytes()).to_string()
                    );
                }
            }
        }
        document["asset"] = serde_json::json!(comp_asset);
        self.write_the_graph_document_bytes(&comp_name, &document.to_string());
    }

    /// Write the graph document of the comp `comp_name` holding its asset UUID and a
    /// `nodes` that is no list, which does not load as a graph.
    fn write_an_unloadable_graph_document(&self, comp_name: &str) {
        self.write_the_graph_document_bytes(
            comp_name,
            &serde_json::json!({
                "asset": self.comp_asset_of(comp_name),
                "nodes": "not a list",
                "links": [],
            })
            .to_string(),
        );
    }

    fn write_the_graph_document_bytes(&self, comp_name: &str, document: &str) {
        let path = self.graph_document_path_of(comp_name);
        create_directory_and_its_missing_parents_at_the_process_umask(
            path.parent().expect("a projects directory"),
        )
        .expect("the projects directory");
        std::fs::write(path, document).expect("the graph document");
    }

    /// Remove the graph document of the comp `comp_name`.
    fn remove_the_graph_document(&self, comp_name: &str) {
        std::fs::remove_file(self.graph_document_path_of(comp_name))
            .expect("the graph document is removed");
    }

    /// Make the graph documents under `comps/` exactly those of `projects_loading`, each
    /// its comp's graph, and of `projects_unloadable`, each one that does not load.
    fn hold_the_projects(&self, projects_loading: &[&str], projects_unloadable: &[&str]) {
        let _ = std::fs::remove_dir_all(self.path().join("comps"));
        for comp_name in projects_loading {
            self.write_the_graph_document(the_graph_of_a_comp_named(comp_name));
        }
        for comp_name in projects_unloadable {
            self.write_an_unloadable_graph_document(comp_name);
        }
    }

    fn run_request(&self) -> ProjectCompsToReadAndLoad {
        ProjectCompsToReadAndLoad {
            project_directory: self.path().to_path_buf(),
            only_the_comp_assets: None,
            keeps_each_loaded_project_whose_node_code_is_unchanged: false,
            from_scratch: None,
        }
    }
}

/// `render`, an open project's root as `graph` renders it, with the nodes and links of each
/// top-level comp it places lifted to its own level, as one comp's own level reads; any other
/// render as it is.
fn the_comps_lifted_out_of(mut render: serde_json::Value) -> serde_json::Value {
    if render["project_root"] != true {
        return render;
    }
    let (mut nodes, mut links) = (Vec::new(), Vec::new());
    for node in render["nodes"].as_array().into_iter().flatten() {
        let fragment = &node["fragment"];
        if node["type"] != streamlib_project_repository::COMP_NODE_TYPE || !fragment.is_object() {
            nodes.push(node.clone());
            continue;
        }
        nodes.extend(fragment["nodes"].as_array().cloned().unwrap_or_default());
        links.extend(fragment["links"].as_array().cloned().unwrap_or_default());
    }
    links.extend(render["links"].as_array().cloned().unwrap_or_default());
    render["nodes"] = serde_json::Value::Array(nodes);
    render["links"] = serde_json::Value::Array(links);
    render
}

/// Each comp the open project `project_id` leaves out, since its document does not read, by
/// its name and the words its project's condition gives for it.
fn the_comps_the_project_leaves_out(runner: &Runner, project_id: &str) -> Vec<(String, String)> {
    runner
        .list_open_projects()
        .into_iter()
        .filter(|listed| listed.project_id == project_id)
        .flat_map(|listed| listed.condition.diagnostics)
        .filter_map(|diagnostic| match diagnostic.place {
            streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticPlaceOnTheWire::Comp {
                comp,
            } => Some((comp, diagnostic.words)),
            _ => None,
        })
        .collect()
}

/// The name of each comp the open project `project_id` places at its top level, in order.
fn the_comps_the_root_places(runner: &Runner, project_id: &str) -> Vec<String> {
    runner
        .loaded_project_of_the_id(project_id)
        .expect("the project is loaded")
        .to_json()
        .expect("the project renders")["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|node| node["name"].as_str().map(str::to_owned))
        .collect()
}

fn records_in(projects_directory: &Path) -> ProjectRecordsInTheStateDirectory {
    ProjectRecordsInTheStateDirectory::open(projects_directory).expect("the records open")
}

/// The record of `project_id` in `projects_directory`, `None` when there is
/// none; one an earlier runtime wrote fails the test.
fn the_current_record_in(projects_directory: &Path, project_id: &str) -> Option<ProjectRecord> {
    match records_in(projects_directory)
        .read(project_id)
        .expect("the record reads")
    {
        Some(ProjectRecordAsRead::Current(record)) => Some(record),
        Some(earlier) => {
            panic!("`{project_id}` is a record an earlier runtime wrote: {earlier:?}")
        }
        None => None,
    }
}

fn the_record_of(projects_directory: &Path, project_id: &str) -> ProjectRecord {
    the_current_record_in(projects_directory, project_id).expect("the record is there")
}

/// A record of the project `comp_name` of `project`.
fn a_record_of(project: &ProjectWithGraphDocuments, comp_name: &str) -> ProjectRecord {
    ProjectRecord::of_a_running_project(
        project.project_id_of(comp_name),
        project.location_of(comp_name),
        &project.project_environment(),
    )
}

/// Write `record` and load it recorded by the runtime, not started — what
/// a recorded project is between its load and its start.
fn a_recorded_project_loaded_without_its_start(
    runner: &Runner,
    projects_directory: &Path,
    record: &ProjectRecord,
) -> Arc<LoadedProjectInThisRuntime> {
    records_in(projects_directory)
        .write(record)
        .expect("the record is written");
    a_project_loaded_from_an_unwritten_record(runner, record)
}

/// Load `record` recorded by the runtime, not started, without writing it —
/// a loaded comp whose record is gone — from a graph of one node.
fn a_project_loaded_from_an_unwritten_record(
    runner: &Runner,
    record: &ProjectRecord,
) -> Arc<LoadedProjectInThisRuntime> {
    let display_name = the_display_name_of_the_comp_at(&record.location, &record.project_id);
    let graph = GraphSnapshot::from_graph_document(the_graph_of_a_comp_named(&display_name))
        .expect("the graph reads");
    runner
        .load_a_recorded_project(OneCompAProjectActionLoads::recorded_by(
            record,
            &display_name,
            &graph,
        ))
        .expect("the recorded project loads")
}

/// The project `comp_name` of `project` loaded by a library host under the id a run
/// records it under, not recorded and not started.
fn a_project_its_host_loaded(
    runner: &Runner,
    project: &ProjectWithGraphDocuments,
    comp_name: &str,
) -> Arc<LoadedProjectInThisRuntime> {
    let graph = GraphSnapshot::from_graph_document(the_graph_of_a_comp_named(comp_name))
        .expect("the graph reads");
    runner
        .load_comp_from_graph_snapshot(
            &graph,
            OptionsForLoadingOneProject::at_project_location(
                project.project_id_of(comp_name),
                project.location_of(comp_name),
            ),
        )
        .expect("the host loads its project")
}

fn refusal_of<T: std::fmt::Debug>(outcome: Result<T>) -> String {
    match outcome {
        Ok(unexpected) => panic!("the action was refused, and it returned {unexpected:?}"),
        Err(refusal) => refusal.to_string(),
    }
}

/// The one project `run` took in, which runs, with its load's tag and its
/// node count.
fn the_one_running_project_of(
    run: &ProjectRunOutcome,
) -> (&ProjectLoadedOrFailedByARun, LoadedProjectTag, usize) {
    match run.projects.as_slice() {
        [
            loaded_project @ ProjectLoadedOrFailedByARun {
                state:
                    ProjectStateAfterItsRun::Running {
                        project_tag,
                        node_count,
                    },
                ..
            },
        ] => (loaded_project, *project_tag, *node_count),
        loaded_projects => {
            panic!("the run took in one running project, and took in {loaded_projects:?}")
        }
    }
}

/// The one project `run` took in, which is failed, and why.
fn the_one_failed_project_of(run: &ProjectRunOutcome) -> (&ProjectLoadedOrFailedByARun, &str) {
    match run.projects.as_slice() {
        [
            loaded_project @ ProjectLoadedOrFailedByARun {
                state: ProjectStateAfterItsRun::Failed { failed_because },
                ..
            },
        ] => (loaded_project, failed_because),
        loaded_projects => {
            panic!("the run took in one failed project, and took in {loaded_projects:?}")
        }
    }
}

/// Makes `projects_directory` refuse every new file until it drops, so a
/// record write fails.
#[cfg(unix)]
struct ProjectsDirectoryRefusingWrites<'a> {
    projects_directory: &'a Path,
}

#[cfg(unix)]
impl<'a> ProjectsDirectoryRefusingWrites<'a> {
    fn from_now_on(projects_directory: &'a Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(projects_directory, std::fs::Permissions::from_mode(0o500))
            .expect("the projects directory is made read-only");
        Self { projects_directory }
    }
}

#[cfg(unix)]
impl Drop for ProjectsDirectoryRefusingWrites<'_> {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            self.projects_directory,
            std::fs::Permissions::from_mode(0o700),
        );
    }
}

/// A previous run's crash pinned on each of `projects`, `SIGSEGV` on each.
fn a_crash_pinned_on(loaded_projects: &[&str]) -> HowThePreviousRuntimeRunEnded {
    HowThePreviousRuntimeRunEnded::Crashed(CrashOfThePreviousRuntimeRun {
        causes_by_implicated_project: loaded_projects
            .iter()
            .map(|loaded_project| (loaded_project.to_string(), "SIGSEGV".to_string()))
            .collect(),
        causes_on_threads_no_project_owns: Vec::new(),
    })
}

/// A stub of the runtime unit's uv, outside every project, that counts its
/// runs.
struct StubRuntimeUnitUv {
    uv: PathBuf,
    uv_runs: PathBuf,
    directory: tempfile::TempDir,
}

impl StubRuntimeUnitUv {
    fn running(body: &str) -> Self {
        let directory = a_temporary_directory_at_owner_only_mode().expect("the uv's directory");
        let uv = directory.path().join("uv");
        let uv_runs = directory.path().join("uv-runs");
        write_an_executable_script_from_a_child_process(
            &uv,
            &format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\n{body}\n",
                uv_runs.display()
            ),
        );
        Self {
            uv,
            uv_runs,
            directory,
        }
    }

    /// A uv whose sync puts back `project`'s `.venv`, which is moved aside
    /// here: the project is left with no venv for the runtime to make.
    fn making_the_venv_moved_aside_from(project: &ProjectWithGraphDocuments) -> Self {
        let stub_uv = Self::running("");
        let venv_uv_makes = stub_uv.directory.path().join("venv-uv-makes");
        std::fs::rename(project.path().join(".venv"), &venv_uv_makes)
            .expect("the venv is moved aside");
        write_an_executable_script_from_a_child_process(
            &stub_uv.uv,
            &format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\ncp -R '{}' .venv\n",
                stub_uv.uv_runs.display(),
                venv_uv_makes.display()
            ),
        );
        stub_uv
    }

    /// A uv whose sync half-makes a `.venv`, then fails writing
    /// `standard_error`.
    fn failing_writing(standard_error: &str) -> Self {
        Self::running(&format!(
            "mkdir -p .venv/bin\necho '{standard_error}' >&2\nexit 1"
        ))
    }

    /// The runtime handed this uv.
    fn handed_to(&self, runner: &Runner) {
        runner
            .set_runtime_unit_uv_executable(self.uv.clone())
            .expect("the runtime is handed its uv");
    }

    /// Each run, by its arguments but the packages it leaves out, which are the PyTorch
    /// build's of the machine the test runs on.
    fn runs(&self) -> Vec<String> {
        std::fs::read_to_string(&self.uv_runs)
            .unwrap_or_default()
            .lines()
            .map(|run| {
                let mut arguments = run.split(' ');
                let mut kept = Vec::new();
                while let Some(argument) = arguments.next() {
                    if argument == "--no-install-package" {
                        arguments.next();
                    } else {
                        kept.push(argument);
                    }
                }
                kept.join(" ")
            })
            .collect()
    }
}

const UV_RESOLUTION_FAILURE: &str =
    "error: No solution found when resolving dependencies: tatolab-sdk==99 is unavailable";

/// A uv whose sync waits for its gate file before it puts back `project`'s
/// `.venv`, moved aside here, and the gate that releases it.
fn a_uv_making_the_venv_once_released(
    project: &ProjectWithGraphDocuments,
) -> (StubRuntimeUnitUv, PathBuf) {
    let stub_uv = StubRuntimeUnitUv::running("");
    let venv_uv_makes = stub_uv.directory.path().join("venv-uv-makes");
    let gate = stub_uv.directory.path().join("released");
    std::fs::rename(project.path().join(".venv"), &venv_uv_makes).expect("the venv is moved aside");
    write_an_executable_script_from_a_child_process(
        &stub_uv.uv,
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\nwhile [ ! -e '{}' ]; do sleep 0.02; done\ncp -R \
             '{}' .venv\n",
            stub_uv.uv_runs.display(),
            gate.display(),
            venv_uv_makes.display()
        ),
    );
    (stub_uv, gate)
}

/// How long a test waits for a project action to reach what it asserts.
const PROJECT_ACTION_TEST_DEADLINE: Duration = Duration::from_secs(30);

/// The project action `action_id` once `reached` holds of it.
fn the_project_action_once(
    runner: &Runner,
    action_id: &str,
    reached: impl Fn(&ProjectLifecycleAction) -> bool,
) -> ProjectLifecycleAction {
    let deadline = Instant::now() + PROJECT_ACTION_TEST_DEADLINE;
    loop {
        let action = runner
            .describe_project_action(action_id)
            .expect("the action is held");
        if reached(&action) {
            return action;
        }
        assert!(
            Instant::now() < deadline,
            "the action never got there: {action:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The project action `action_id` once it has finished.
fn the_project_action_once_finished(runner: &Runner, action_id: &str) -> ProjectLifecycleAction {
    the_project_action_once(runner, action_id, |action| action.state.is_finished())
}

fn project_open_or_reload_request_of(project_directory: &Path) -> ProjectOpenOrReloadRequest {
    ProjectOpenOrReloadRequest {
        project_directory: project_directory.to_path_buf(),
        from_scratch: None,
    }
}

/// `project`, opened on `runner`, which loads it running, and its open's action once done.
fn a_project_opened_on(
    runner: &Runner,
    project: &ProjectWithGraphDocuments,
) -> ProjectLifecycleAction {
    let (stub_uv, gate) = a_uv_making_the_venv_once_released(project);
    stub_uv.handed_to(runner);
    std::fs::write(&gate, "").unwrap();
    let queued = runner
        .open_project(project_open_or_reload_request_of(project.path()))
        .expect("an open of a project is queued");
    let opened = the_project_action_once_finished(runner, &queued.action_id);
    assert_eq!(
        opened.state,
        ProjectLifecycleActionState::Done,
        "{opened:?}"
    );
    opened
}

/// Reload the open `project` on `runner` and answer the action once it is done.
fn the_project_reloaded(
    runner: &Runner,
    project: &ProjectWithGraphDocuments,
) -> ProjectLifecycleAction {
    let queued = runner
        .reload_project(project_open_or_reload_request_of(project.path()))
        .expect("a reload of an open project is queued");
    let reloaded = the_project_action_once_finished(runner, &queued.action_id);
    assert_eq!(
        reloaded.state,
        ProjectLifecycleActionState::Done,
        "{reloaded:?}"
    );
    reloaded
}

/// The pending actions on the record of `project_id`, as `(action, kind)`.
fn the_pending_project_actions_on(
    projects_directory: &Path,
    project_id: &str,
) -> Vec<(String, PendingProjectActionKind)> {
    the_record_of(projects_directory, project_id)
        .pending_project_actions
        .into_iter()
        .map(|pending| (pending.action_id, pending.kind))
        .collect()
}

mod comps_held_from_their_documents;
mod graph_documents;
mod node_types_their_describe_refuses;
mod project_action_queue;
mod project_lifecycle;
mod project_records;
mod project_removal;
mod project_venv;
mod projects_opened_running;
mod projects_preparing_or_closed;
mod recorded_project_reload;
mod refused_starts_made_again;
mod run_refusals;
mod views_that_do_not_open;
