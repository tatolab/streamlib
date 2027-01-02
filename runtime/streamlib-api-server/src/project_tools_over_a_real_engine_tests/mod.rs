// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The project tools over a real engine: a project run over a `/mcp/stdio`
//! connection outlives the connection and the local API, `logs` pages a
//! comp's records by sequence number, and `list_open_projects`,
//! `close_project`, `remove_project` and the comp asset tools act on
//! an engine recording its projects in a temporary state
//! directory, `open_viewer` opens only over `/mcp/stdio`, and graph edits are
//! transactions kept in a comp's graph document that each author's `undo` reverses.
//!
//! A project's start creates the engine's GPU context, so the GPU-free tests
//! load without starting — through the engine's own loads, or a runtime whose
//! `open_project` loads an empty comp — and the tests that run a project's
//! graph document end to end are gated on `hardware-tests`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use rmcp::RoleClient;
use rmcp::service::RunningService;
use serde_json::{Value, json};
use streamlib::sdk::context::RuntimeContextFullAccess;
use streamlib::sdk::descriptors::{
    FunctionNodeLanguage, NodeClassImportPath, NodeClassShortName, NodeDescriptor, NodeKind,
    PinDeclaration, PinGroupDescriptor, PinType, PortDescriptor,
};
use streamlib::sdk::error::Result;
use streamlib::sdk::graph_snapshot::GraphSnapshot;
use streamlib::sdk::nodes::NODE_REGISTRY;
use streamlib::sdk::runtime::{
    OpenProjectListing, OperationsOnTheProjectsLoadedInThisRuntime, OptionsForLoadingOneProject,
    ProjectActionQueued, ProjectEnvironment, ProjectLocation, ProjectOpenOrReloadRequest,
    ProjectRecord, ProjectRecordAsRead, ProjectRecordsInTheStateDirectory, Runner,
    RuntimeOperations,
};
#[cfg(unix)]
use streamlib_control_contract::PROJECT_LOG_RECORDS_PER_NOTIFICATION;
use streamlib_project_repository::{COMP_NODE_TYPE, GRAPH_OUTPUT_NODE_TYPE};
use uuid::Uuid;

use crate::control_plane_stub_support::LocalApiServedOnAFreshSocket;
use crate::mcp::tests::{first_text_block_json, tool_call_result};
use crate::mcp_stdio_upgrade::tests::rmcp_client_over_the_upgraded_stream;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

mod a_project_outliving_its_connection_tests;
mod an_agents_edits_held_as_one_change_tests;
mod an_edit_a_placement_refuses_tests;
mod an_edit_applied_or_refused_whole_tests;
mod an_edit_recorded_before_the_update_tests;
mod built_in_value_input_set_while_playing_tests;
mod bundle_frame_link_tests;
mod bundle_member_link_tests;
mod bundle_type_offered_by_its_project_tests;
mod canvas_group_and_note_tests;
mod collapsed_selection_and_placed_comp_tests;
mod connection_wire_tests;
mod constant_typed_by_its_pin_type_tests;
mod contents_of_a_node_read_on_their_own_tests;
mod convert_node_inserted_on_a_link_tests;
mod convert_node_inside_a_placed_comp_tests;
mod device_taken_over_live_tests;
mod external_control_binding_tests;
mod failure_kinds_served_tests;
mod graph_action_feed_and_subscription_tests;
mod graph_answer_read_through_the_contract_tests;
mod graph_edit_transaction_and_undo_tests;
mod graph_edits_of_a_playing_comp_tests;
mod graph_generator_fragment_tests;
mod graph_input_retype_worked_out_before_the_edit_tests;
mod graph_input_retyped_through_transact_tests;
mod graph_reads_of_a_render;
use graph_reads_of_a_render::*;
mod comp_input_of_a_playing_project_tests;
mod comp_named_by_its_id_tests;
mod imported_and_nested_comp_fragment_tests;
mod input_value_lifetime_tests;
mod input_value_set_live_tests;
mod input_value_set_tests;
mod input_value_test_node;
mod link_candidates_checked_before_one_is_made_tests;
mod link_checked_before_it_is_made_tests;
mod live_input_change_restarting_nothing_tests;
mod live_performance_tests;
mod loop_closing_link_judged_before_commit_tests;
mod node_counting_its_builds;
mod node_handed_its_settings_live_tests;
mod node_holding_the_stub_device_as_a_computed_value;
mod node_type_group_tests;
mod node_type_reads_tests;
mod node_types_of_the_graph_itself_tests;
mod performance_recording_tests;
mod pin_group_count_set_as_an_input_value_tests;
mod pin_group_edit_tests;
mod pin_retyped_by_its_input_tests;
mod played_project_end_to_end_tests;
mod project_conversion_named_on_a_link_tests;
mod project_create_open_and_cancel_tests;
mod project_listing_actions_and_record_tests;
mod project_log_tests;
mod project_node_type_listing_tests;
mod project_view_and_graph_input_tests;
mod project_zip_import_tests;
mod reactive_reader_rule_of_a_transaction_tests;
mod renamed_pin_tests;
mod stub_exclusive_device;
mod tensor_to_texture_input_set_while_playing_tests;
mod texture_format_convert_inserted_on_a_link_tests;
mod trigger_fire_tests;
mod two_open_copies_of_a_project_tests;
mod typed_pin_link_tests;
mod value_input_linked_after_a_live_add_tests;
mod venv_sync_project_action_resource_tests;
mod view_option_set_while_playing_tests;
mod view_output_of_a_playing_project_tests;

/// A native source with one output port, `video`, and nothing to do.
#[streamlib::sdk::node(execution = manual, output("video", pin_type = Texture, formats = ["rgba8_unorm"]))]
pub(crate) fn project_tools_test_source() {}

fn register_the_project_tools_test_source_once() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<ProjectToolsTestSource::Node>());
}

/// The graph of a comp named `comp_name`: one [`ProjectToolsTestSource`] named `source`.
fn the_graph_of_a_comp_named(comp_name: &str) -> Value {
    json!({
        "comp": comp_name,
        "nodes": [{
            "id": Uuid::new_v5(&Uuid::NAMESPACE_OID, comp_name.as_bytes()),
            "name": "source",
            "type": ProjectToolsTestSource::node_class_import_path().as_str(),
        }],
        "links": [],
    })
}

/// Write `script` to `path` executable from a child process, so no thread of
/// this one holds the file open for writing when another execs it.
fn write_an_executable_script_from_a_child_process(path: &Path, script: &str) {
    use std::io::Write;
    let mut script_writer = std::process::Command::new("/bin/sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("a shell writes the script");
    script_writer
        .stdin
        .take()
        .expect("the shell's standard input is piped")
        .write_all(script.as_bytes())
        .expect("the script reaches the shell");
    assert!(script_writer.wait().expect("the shell exits").success());
}

/// A venv interpreter that answers the runtime's probe and runs nothing else.
const STUB_VENV_INTERPRETER_ANSWERING_THE_PROBE: &str = "#!/bin/sh\nexit 0\n";

/// The name every test project's `tatolab-project.json` gives it.
const TEST_PROJECT_NAME: &str = "rig";

/// A project of its own UUID whose comps are the graph documents under `comps/`, and
/// whose `.venv/bin/python` answers the runtime's probe.
struct ProjectWithGraphDocuments {
    _project_directory_removed_on_drop: tempfile::TempDir,
    /// The project directory with its symlinks resolved, as the runtime records
    /// it: macOS's temporary directory is a symlink.
    resolved_project_directory: PathBuf,
    project: Uuid,
}

impl ProjectWithGraphDocuments {
    /// A project with a venv holding one graph document, `graph`'s, named after its comp.
    fn holding(graph: Value) -> Self {
        let project = Self::with_no_venv();
        create_directory_and_its_missing_parents_at_the_process_umask(
            project.interpreter().parent().expect("the venv's bin"),
        )
        .expect("the venv's bin directory");
        std::fs::write(project.path().join(".venv/pyvenv.cfg"), "").expect("the venv's config");
        write_an_executable_script_from_a_child_process(
            &project.interpreter(),
            STUB_VENV_INTERPRETER_ANSWERING_THE_PROBE,
        );
        project.write_the_graph_document(graph);
        project
    }

    /// A project with no venv and no graph document.
    fn with_no_venv() -> Self {
        let project_directory =
            a_temporary_directory_at_owner_only_mode().expect("a project directory");
        let resolved_project_directory = resolve_every_link_in(project_directory.path())
            .expect("the project directory resolves");
        let project = Self {
            _project_directory_removed_on_drop: project_directory,
            resolved_project_directory,
            project: Uuid::new_v4(),
        };
        std::fs::write(
            project.path().join("pyproject.toml"),
            "[project]\nname = \"project\"\n",
        )
        .expect("the project's pyproject.toml");
        std::fs::write(
            project.path().join("tatolab-project.json"),
            json!({ "project": project.project, "name": TEST_PROJECT_NAME, "dependencies": [] })
                .to_string(),
        )
        .expect("the project's tatolab-project.json");
        project
    }

    /// Write `graph` as the graph document of the comp its `comp` names, holding that comp's
    /// asset UUID and not the `comp` key, which only names the document to write; a graph
    /// naming no `comp`, as one read back from disk, is the document of the comp its `asset` is.
    fn write_the_graph_document(&self, graph: Value) {
        let mut document = graph;
        let comp_name = match document
            .as_object_mut()
            .and_then(|document| document.remove("comp"))
        {
            Some(comp) => comp.as_str().expect("the graph names its comp").to_owned(),
            None => self.the_comp_whose_asset_is(&document["asset"]),
        };
        document["asset"] = json!(self.comp_asset_of(&comp_name));
        self.write_the_graph_document_text(&comp_name, &document.to_string());
    }

    /// The name of the comp whose graph document on disk holds `asset`.
    fn the_comp_whose_asset_is(&self, asset: &Value) -> String {
        std::fs::read_dir(self.path().join("comps"))
            .expect("the project's comps read")
            .filter_map(|entry| {
                let file_name = entry.ok()?.file_name().into_string().ok()?;
                let comp_name = file_name.strip_suffix(".comp.json")?.to_owned();
                (&self.the_graph_document_of(&comp_name)["asset"] == asset).then_some(comp_name)
            })
            .next()
            .unwrap_or_else(|| panic!("no comp of the project holds the asset {asset}"))
    }

    /// Write the graph document of the comp `comp_name` holding its asset UUID and a
    /// `nodes` that is no list, which does not load as a graph.
    fn write_an_unloadable_graph_document(&self, comp_name: &str) {
        self.write_the_graph_document_text(
            comp_name,
            &json!({ "asset": self.comp_asset_of(comp_name), "nodes": "not a list" }).to_string(),
        );
    }

    fn write_the_graph_document_text(&self, comp_name: &str, document: &str) {
        let projects_directory = self.path().join("comps");
        create_directory_and_its_missing_parents_at_the_process_umask(&projects_directory)
            .expect("the projects directory");
        std::fs::write(
            projects_directory.join(format!("{comp_name}.comp.json")),
            document,
        )
        .expect("the graph document");
    }

    fn path(&self) -> &Path {
        &self.resolved_project_directory
    }

    fn interpreter(&self) -> PathBuf {
        self.path().join(".venv").join("bin").join("python")
    }

    /// The comp asset UUID of this project's comp `comp_name`.
    fn comp_asset_of(&self, comp_name: &str) -> Uuid {
        Uuid::new_v5(&self.project, comp_name.as_bytes())
    }

    /// Where this project's comp `comp_name` lives.
    fn location_of(&self, comp_name: &str) -> ProjectLocation {
        ProjectLocation {
            project_directory: self.path().to_path_buf(),
            project: self.project,
            comp_asset: self.comp_asset_of(comp_name),
        }
    }

    /// The id the open project runs under, its comp `comp_name` among those it places.
    fn project_id_of(&self, _comp_name: &str) -> String {
        ProjectLocation {
            comp_asset: self.project,
            ..self.location_of(TEST_PROJECT_NAME)
        }
        .project_id_named(
            TEST_PROJECT_NAME,
            streamlib_project_repository::PROJECT_ROOT_GRAPH_DOCUMENT_PATH
                .trim_end_matches(".comp.json"),
        )
    }

    fn project_environment(&self) -> ProjectEnvironment {
        ProjectEnvironment {
            project_directory: self.path().to_path_buf(),
            interpreter: self.interpreter(),
        }
    }
}

/// An engine handed a lend directory, keeping its projects in a temporary
/// state directory.
struct AnEngineRecordingItsProjectsInATemporaryStateDirectory {
    engine: Arc<Runner>,
    projects_directory: PathBuf,
    _state_directory: tempfile::TempDir,
}

impl AnEngineRecordingItsProjectsInATemporaryStateDirectory {
    fn new() -> Self {
        register_the_project_tools_test_source_once();
        let engine = Runner::new().expect("the engine builds");
        engine
            .set_node_interpreter_lend_directory(PathBuf::from("/opt/tatolab/lib/tatolab/lend"))
            .expect("the lend directory is handed over");
        let state_directory =
            a_temporary_directory_at_owner_only_mode().expect("a state directory");
        let projects_directory = state_directory.path().join("projects");
        engine
            .record_projects_in_the_state_directory(&projects_directory)
            .expect("the engine records its projects there");
        engine
            .set_performance_recordings_directory(
                state_directory.path().join("recordings"),
                Err("this engine was handed no program".to_owned()),
            )
            .expect("the engine saves its recordings there");
        Self {
            engine,
            projects_directory,
            _state_directory: state_directory,
        }
    }

    fn operations_on_the_loaded_projects(
        &self,
    ) -> Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime> {
        Arc::clone(&self.engine) as Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>
    }

    fn project_records(&self) -> ProjectRecordsInTheStateDirectory {
        ProjectRecordsInTheStateDirectory::open(&self.projects_directory)
            .expect("the projects directory opens")
    }

    /// The record of `project_id` this runtime wrote.
    fn current_record_of(&self, project_id: &str) -> Option<ProjectRecord> {
        match self.project_records().read(project_id).unwrap() {
            Some(ProjectRecordAsRead::Current(record)) => Some(record),
            Some(earlier) => {
                panic!("`{project_id}` is a record of an earlier runtime: {earlier:?}")
            }
            None => None,
        }
    }
}

/// The JSON a tool's successful result states, or the text of its refusal.
fn tool_answer(tool_result: &Value) -> std::result::Result<Value, String> {
    if tool_result["isError"] == true {
        return Err(crate::mcp::tests::the_refusal_of_a_tool_result(tool_result).runtime_words);
    }
    Ok(first_text_block_json(tool_result))
}

async fn tool_call_over_the_connection(
    client: &RunningService<RoleClient, ()>,
    tool_name: &str,
    arguments: Value,
) -> Value {
    let request = crate::mcp::tests::the_tool_call_that_reaches(tool_name, &arguments);
    serde_json::to_value(
        client
            .call_tool(request)
            .await
            .unwrap_or_else(|failure| panic!("`{tool_name}` failed below the protocol: {failure}")),
    )
    .unwrap()
}

/// The one project a finished project action took in.
fn the_one_project_of(action: &Value) -> &Value {
    match action["projects"].as_array().map(Vec::as_slice) {
        Some([loaded_project]) => loaded_project,
        _ => panic!("the action took in one project: {action}"),
    }
}

/// `describe_project_action`'s answer for the open of `project_directory` that
/// `open_project` queued, once it has finished.
async fn the_run_of_the_project_once_finished(
    operations_on_the_loaded_projects: &Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    project_directory: &Path,
) -> Value {
    the_action_a_tool_queued_once_finished(
        "open_project",
        operations_on_the_loaded_projects,
        project_directory,
    )
    .await
}

/// `describe_project_action`'s answer for the action the tool `tool_name` queued on
/// `project_directory`, once it has finished.
async fn the_action_a_tool_queued_once_finished(
    tool_name: &str,
    operations_on_the_loaded_projects: &Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    project_directory: &Path,
) -> Value {
    let queued = tool_answer(
        &tool_call_result(
            Arc::clone(operations_on_the_loaded_projects),
            tool_name,
            json!({ "project_directory": project_directory }),
        )
        .await,
    )
    .expect("an action on a project is queued");
    the_project_action_once_finished(
        operations_on_the_loaded_projects,
        queued["action"].as_str().expect("the action's id"),
    )
    .await
}

/// The listing `list_open_projects` gives of the project `project_id`.
async fn the_listing_of(
    operations_on_the_loaded_projects: &Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    project_id: &str,
) -> Value {
    let listed = tool_answer(
        &tool_call_result(
            Arc::clone(operations_on_the_loaded_projects),
            "list_open_projects",
            json!({}),
        )
        .await,
    )
    .expect("list_open_projects answers");
    listed["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|listing| listing["project_id"] == project_id)
        .unwrap_or_else(|| panic!("`{project_id}` is listed: {listed}"))
        .clone()
}

/// `describe_project_action`'s answer for `action` once its `state` is `done`, `failed` or
/// `canceled`.
async fn the_project_action_once_finished(
    operations_on_the_loaded_projects: &Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    action: &str,
) -> Value {
    the_project_action_once(operations_on_the_loaded_projects, action, |described| {
        ["done", "failed", "canceled"].contains(&described["state"].as_str().unwrap_or_default())
    })
    .await
}

/// `describe_project_action`'s answer for `action` once `reached` holds of it.
async fn the_project_action_once(
    operations_on_the_loaded_projects: &Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    action: &str,
    reached: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let described = tool_answer(
            &tool_call_result(
                Arc::clone(operations_on_the_loaded_projects),
                "describe_project_action",
                json!({ "action": action }),
            )
            .await,
        )
        .expect("the action is held");
        if reached(&described) {
            return described;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the action never got there: {described}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A native sink with one input port, `video`, and nothing to do.
#[streamlib::sdk::node(
    execution = manual,
    input("video", delivery_profile = "newest", pin_type = Texture)
)]
pub(crate) fn project_tools_test_sink() {}

fn register_the_project_tools_test_sink_once() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<ProjectToolsTestSink::Node>());
}

/// The UUID the graph document of [`a_project_whose_main_comp_holds_one_source`] gives its
/// one node.
const SOURCE_NODE_UUID: &str = "5a5a5a5a-5a5a-4a5a-8a5a-5a5a5a5a5a5a";

/// A project whose comp `main` holds one [`ProjectToolsTestSource`] named `source`, by
/// [`SOURCE_NODE_UUID`].
fn a_project_whose_main_comp_holds_one_source() -> ProjectWithGraphDocuments {
    register_the_project_tools_test_sink_once();
    let mut graph = the_graph_of_a_comp_named("main");
    graph["nodes"][0]["id"] = json!(SOURCE_NODE_UUID);
    ProjectWithGraphDocuments::holding(graph)
}

impl ProjectWithGraphDocuments {
    /// The graph document of this project's comp `comp_name`, as it is on disk now.
    fn the_graph_document_of(&self, comp_name: &str) -> Value {
        serde_json::from_slice(
            &std::fs::read(
                self.path()
                    .join("comps")
                    .join(format!("{comp_name}.comp.json")),
            )
            .expect("the graph document reads"),
        )
        .expect("the graph document is JSON")
    }

    /// The graph document of this project's comp `comp_name` as its project reads it to
    /// edit it, each link onto a placed comp naming the port by the name it is declared under.
    fn the_graph_document_as_its_project_reads_it(&self, comp_name: &str) -> Value {
        streamlib_project_repository::ProjectRepository::open(self.path())
            .expect("the project opens")
            .comp_graph_document(
                self.the_graph_document_of(comp_name)["asset"]
                    .as_str()
                    .and_then(|asset| Uuid::parse_str(asset).ok())
                    .expect("the graph document names its comp asset"),
            )
            .expect("the graph document reads")
            .to_value()
    }
}

impl AnEngineRecordingItsProjectsInATemporaryStateDirectory {
    /// Load `project`'s comp `comp_name` from its graph document on disk as its library
    /// host would, not started; returns its id.
    fn a_comp_loaded_from_its_graph_document(
        &self,
        project: &ProjectWithGraphDocuments,
        comp_name: &str,
    ) -> String {
        self.a_comp_loaded_from_the_graph_document_of_the_comp_asset(
            project,
            comp_name,
            project.comp_asset_of(comp_name),
        )
    }

    /// Load `project`'s comp `comp_name` from its graph document on disk, start it and wait
    /// until each of its nodes runs; returns its id.
    fn a_comp_started_from_its_graph_document(
        &self,
        project: &ProjectWithGraphDocuments,
        comp_name: &str,
    ) -> String {
        let project_id = self.a_comp_loaded_from_its_graph_document(project, comp_name);
        let loaded_project = self
            .engine
            .loaded_project_of_the_id(&project_id)
            .expect("the project is loaded");
        loaded_project.start().expect("the project starts");
        loaded_project
            .wait_until_every_node_is_running(Duration::from_secs(30))
            .expect("every node runs");
        project_id
    }

    /// Load `project` as an open project loads, its comp `comp_name` among those its root
    /// places, not started, unless it is loaded already; returns the id the project runs under.
    fn a_comp_loaded_from_the_graph_document_of_the_comp_asset(
        &self,
        project: &ProjectWithGraphDocuments,
        comp_name: &str,
        comp_asset: Uuid,
    ) -> String {
        let project_location = ProjectLocation {
            comp_asset: project.project,
            ..project.location_of(comp_name)
        };
        let project_id = project.project_id_of(comp_name);
        if self.engine.loaded_project_of_the_id(&project_id).is_ok() {
            return project_id;
        }
        let top_level = streamlib_project_repository::the_top_level_comp_documents(
            project.path(),
            project.project,
        )
        .expect("the project's graph documents read");
        assert!(
            top_level
                .iter()
                .any(|comp| comp.comp_asset(project.project) == comp_asset),
            "the comp `{comp_name}` is one the project places at its top level"
        );
        let root = streamlib_project_repository::the_project_root_graph_document(
            &streamlib_project_repository::TatolabProjectFile::read_from_project_directory(
                project.path(),
            )
            .expect("the project's file reads"),
            project.path(),
            &top_level,
        );
        self.engine
            .load_comp_from_graph_snapshot(
                &GraphSnapshot::from_graph_document(
                    streamlib_project_repository::graph_document_as_its_project_reads_it(
                        project.path(),
                        &root,
                        &streamlib_project_repository::CompDocumentsAnEditStaged::default(),
                    )
                    .expect("each comp the project places resolves"),
                )
                .expect("the project's graph parses"),
                OptionsForLoadingOneProject::at_project_location(
                    project_id.clone(),
                    project_location,
                )
                .in_project_environment(project.project_environment())
                .with_display_name(TEST_PROJECT_NAME),
            )
            .expect("the project loads");
        project_id
    }

    /// The live graph of the open project `project_id` names, each comp its root places lifted
    /// to one level: the nodes and links of every comp it runs, as each comp's own level
    /// renders them.
    /// Open `project` by a run, as a host opening it would; returns the id it runs under.
    pub(super) async fn a_project_opened_by_its_run(
        &self,
        project: &ProjectWithGraphDocuments,
    ) -> String {
        let opened = the_run_of_the_project_once_finished(
            &self.operations_on_the_loaded_projects(),
            project.path(),
        )
        .await;
        assert_eq!(opened["state"], "done", "{opened}");
        project.project_id_of(TEST_PROJECT_NAME)
    }

    /// The name of each comp the running project `project_id` places at its root, sorted.
    fn the_comps_the_running_project_places(&self, project_id: &str) -> Vec<String> {
        let root = self
            .engine
            .runtime_operations_of_the_project_a_call_names(project_id)
            .expect("the project is loaded")
            .to_json()
            .expect("the graph renders");
        let mut names: Vec<String> = the_entries_held_in(&root, "nodes")
            .filter_map(|node| node["name"].as_str().map(str::to_owned))
            .collect();
        names.sort_unstable();
        names
    }

    /// The running graph of the comp `comp_name` the project `project_id` places at its root,
    /// lifted into one level as [`Self::the_live_graph_of`] lifts each comp.
    fn the_live_graph_of_the_comp(&self, project_id: &str, comp_name: &str) -> Value {
        let mut render = self
            .engine
            .runtime_operations_of_the_project_a_call_names(project_id)
            .expect("the project is loaded")
            .to_json()
            .expect("the graph renders");
        if let Some(placements) = render["nodes"].as_array_mut() {
            placements.retain(|placing| placing["name"] == comp_name);
        }
        each_comp_of_a_project_render_lifted_into_one_level(render)
    }

    fn the_live_graph_of(&self, project_id: &str) -> Value {
        each_comp_of_a_project_render_lifted_into_one_level(
            self.engine
                .runtime_operations_of_the_project_a_call_names(project_id)
                .expect("the project is loaded")
                .to_json()
                .expect("the graph renders"),
        )
    }

    /// `project` opened, which starts its comp `main`, served over a fresh socket; answers the
    /// project id and the control plane serving it.
    async fn the_comp_main_of_the_project_started_and_served(
        &self,
        project: &ProjectWithGraphDocuments,
    ) -> (
        String,
        crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient,
    ) {
        let operations_on_the_loaded_projects = self.operations_on_the_loaded_projects();
        let opened = the_run_of_the_project_once_finished(
            &operations_on_the_loaded_projects,
            project.path(),
        )
        .await;
        assert_eq!(opened["state"], "done", "{opened}");
        let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
            Arc::clone(&operations_on_the_loaded_projects),
        )
        .await;
        (project.project_id_of("main"), served)
    }
}

/// Each node's name in `graph`, sorted, leaving out a node a comp not started holds
/// pending its deletion at the start.
fn sorted_node_names_in(graph: &Value) -> Vec<String> {
    let graph = &each_comp_of_a_project_render_lifted_into_one_level(graph.clone());
    let mut names: Vec<String> = the_entries_held_in(graph, "nodes")
        .filter_map(|node| node["name"].as_str().map(str::to_owned))
        .collect();
    names.sort_unstable();
    names
}

/// The entries of `graph`'s `key`, `nodes` or `links`, leaving out one pending its deletion.
fn the_entries_held_in<'graph>(
    graph: &'graph Value,
    key: &str,
) -> impl Iterator<Item = &'graph Value> {
    graph[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["components"]["pending_deletion"] != true)
}

/// Each link in `graph` as `source/port -> target/port`, by node name, leaving out a link
/// pending its deletion.
fn links_by_node_name_in(graph: &Value) -> Vec<String> {
    let graph = &each_comp_of_a_project_render_lifted_into_one_level(graph.clone());
    let name_of = |end: &Value| {
        let node = end["node"].as_str().unwrap_or_default();
        graph["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|candidate| candidate["id"] == node)
            .and_then(|candidate| candidate["name"].as_str())
            .unwrap_or(node)
            .to_owned()
    };
    the_entries_held_in(graph, "links")
        .map(|link| {
            format!(
                "{}/{} -> {}/{}",
                name_of(&link["source"]),
                link["source"]["port"].as_str().unwrap_or_default(),
                name_of(&link["target"]),
                link["target"]["port"].as_str().unwrap_or_default(),
            )
        })
        .collect()
}

fn an_agent_named(name: &str) -> Value {
    json!({ "kind": "agent", "name": name })
}

/// The next notification `subscriber` is sent under `method`, skipping any other.
async fn the_next_notification_under(
    subscriber: &mut crate::control_json_rpc_adapter::tests::ControlWebSocketMessages,
    method: &str,
) -> Value {
    loop {
        let message = subscriber.next_message().await;
        if message["method"] == method {
            return message["params"].clone();
        }
    }
}

/// The next message that answers a request, past every notification sent before it.
async fn the_next_answer_but_its_notifications(
    subscriber: &mut crate::control_json_rpc_adapter::tests::ControlWebSocketMessages,
) -> Value {
    loop {
        let message = subscriber.next_message().await;
        if message.get("id").is_some() {
            return message;
        }
    }
}

/// A conversion a refused link names to place between its two ends: its node type, and the input
/// and output the link would run through.
#[derive(Clone, Copy)]
struct ConversionToPlace<'names> {
    node_type: &'names str,
    input_port: &'names str,
    output_port: &'names str,
}

impl AnEngineRecordingItsProjectsInATemporaryStateDirectory {
    /// The params of the `transact` placing `conversion` between the two ends of `link`, in the
    /// loaded project `project_id`: `connect` refuses `link` with `link_needs_a_module_conversion`,
    /// naming `conversion`, and suggests that call, and `check_link` answers the same refusal and
    /// call. Each end of `link` is a node's UUID.
    async fn the_call_placing_the_conversion_a_refused_link_names(
        &self,
        project_id: &str,
        link: &Value,
        conversion: ConversionToPlace<'_>,
    ) -> Value {
        use streamlib_runtime_client_contract::local_api_wire_contract::{
            ControlOperationRefusalCode, SuggestedOperationCall,
        };
        let mut connect = link.clone();
        connect["author"] = an_agent_named("alice");
        let refusal = self
            .the_answer_or_the_refusal_of("connect", connect)
            .await
            .expect_err("connect never places a conversion a module or a project states");

        assert_eq!(
            refusal.refusal_code,
            ControlOperationRefusalCode::LinkNeedsAModuleConversion,
            "{refusal:?}"
        );
        assert!(
            refusal
                .runtime_words
                .contains(&format!("`{}`", conversion.node_type)),
            "{refusal:?}"
        );
        let Some(SuggestedOperationCall { operation, params }) = refusal.suggested_call.clone()
        else {
            panic!("the refusal suggests the call that places the conversion: {refusal:?}");
        };
        assert_eq!(operation, "transact");
        let params = Value::Object(params);
        assert_eq!(
            params,
            json!({ "operations": [
                { "operation": "add_node", "comp": project_id,
                  "type": conversion.node_type, "as": "conversion" },
                { "operation": "connect", "comp": project_id,
                  "source": link["source"],
                  "target": { "node": "conversion", "port": conversion.input_port } },
                { "operation": "connect", "comp": project_id,
                  "source": { "node": "conversion", "port": conversion.output_port },
                  "target": link["target"] },
            ]})
        );

        let checked = self
            .the_answer_or_the_refusal_of("check_link", link.clone())
            .await
            .unwrap_or_else(|refusal| panic!("check_link answers: {refusal:?}"));
        assert_eq!(checked["outcome"], "refused", "{checked}");
        assert_eq!(
            checked["refusal"]["refusal_code"], "link_needs_a_module_conversion",
            "{checked}"
        );
        assert_eq!(
            checked["refusal"]["suggested_call"],
            serde_json::to_value(&refusal.suggested_call).unwrap(),
            "check_link suggests the call connect suggests"
        );
        params
    }
}

/// The port `name`, typed `pin_type`.
fn a_typed_port(name: &str, pin_type: PinType) -> PortDescriptor {
    PortDescriptor::new(name, "", true, PinDeclaration::exactly(pin_type))
        .with_delivery_profile("newest")
}

/// The Python function node type `node_type` taking `inputs` and giving `outputs`.
fn a_python_function_node_type(
    node_type: &str,
    inputs: Vec<PortDescriptor>,
    outputs: Vec<PortDescriptor>,
) -> NodeDescriptor {
    let node_type = NodeClassImportPath::new(node_type).expect("a node type");
    let short_name = node_type.as_str().rsplit(':').next().expect("a short name");
    let mut descriptor = NodeDescriptor::new(
        NodeClassShortName::new(short_name).expect("a short name"),
        node_type,
        "a Python function node type a test registers",
    );
    descriptor.node_kind = NodeKind::Function {
        language: FunctionNodeLanguage::Python,
    };
    descriptor.inputs = inputs;
    descriptor.outputs = outputs;
    descriptor
}
