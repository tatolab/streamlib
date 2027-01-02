// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project run over a `/mcp/stdio` connection outlives the connection and the local API, against
//! an engine whose run loads an empty project without starting it.

use super::*;
use streamlib::sdk::runtime::GraphicsWorkToCount;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

/// The action the runtime [`AnEngineWhoseRunLoadsAnEmptyProjectWithoutStartingIt`]
/// answers every run with.
const ACTION_ID_THE_EMPTY_PROJECT_RUN_ANSWERS: &str = "R-empty-1";

/// A runtime whose `open_project` and `reload_project` load an empty comp under the project
/// folder's name, standing in for an id, without reading or starting it — a
/// GPU-free stand-in for the engine's own run — answering
/// [`ACTION_ID_THE_EMPTY_PROJECT_RUN_ANSWERS`], and hands every other call to the engine.
struct AnEngineWhoseRunLoadsAnEmptyProjectWithoutStartingIt {
    engine: Arc<Runner>,
    project_directory: tempfile::TempDir,
}

impl AnEngineWhoseRunLoadsAnEmptyProjectWithoutStartingIt {
    fn new() -> Self {
        Self {
            engine: Runner::new().expect("the engine builds"),
            project_directory: a_temporary_directory_at_owner_only_mode()
                .expect("a project directory"),
        }
    }
}

impl OperationsOnTheProjectsLoadedInThisRuntime
    for AnEngineWhoseRunLoadsAnEmptyProjectWithoutStartingIt
{
    fn this_machines_name(&self) -> &streamlib::sdk::runtime::MachineName {
        self.engine.this_machines_name()
    }
    fn describe_this_runtime(
        &self,
    ) -> streamlib_runtime_client_contract::local_api_wire_contract::DescribeRuntimeToolResult {
        self.engine.describe_this_runtime()
    }
    fn list_audio_capture_devices(
        &self,
    ) -> Result<
        streamlib_runtime_client_contract::local_api_wire_contract::ListAudioCaptureDevicesToolResult,
    >{
        self.engine.list_audio_capture_devices()
    }
    fn list_video_capture_devices(
        &self,
    ) -> Result<
        streamlib_runtime_client_contract::local_api_wire_contract::ListVideoCaptureDevicesToolResult,
    >{
        self.engine.list_video_capture_devices()
    }
    fn runtime_operations_of_the_project_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Arc<dyn RuntimeOperations>> {
        self.engine
            .runtime_operations_of_the_project_a_call_names(project_id)
    }
    fn loaded_project_identity_of_the_project_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<streamlib::sdk::pubsub::LoadedProjectIdentity> {
        self.engine
            .loaded_project_identity_of_the_project_a_call_names(project_id)
    }
    fn live_performance_of_the_project_since(
        &self,
        project_id: &str,
        last_sent: Option<streamlib::sdk::runtime::LivePerformanceLastSent>,
    ) -> Result<
        Option<(
            streamlib_runtime_client_contract::local_api_wire_contract::LivePerformanceMeasuredOnTheWire,
            streamlib::sdk::runtime::LivePerformanceLastSent,
        )>,
    >{
        self.engine
            .live_performance_of_the_project_since(project_id, last_sent)
    }
    fn pictures_finished_since(
        &self,
        project_id: &str,
        node: Uuid,
        last_sent: Option<streamlib::sdk::runtime::FinishedPicturesLastSent>,
    ) -> Result<
        Option<(
            streamlib_runtime_client_contract::local_api_wire_contract::PicturesFinishedOnTheWire,
            streamlib::sdk::runtime::FinishedPicturesLastSent,
        )>,
    > {
        self.engine
            .pictures_finished_since(project_id, node, last_sent)
    }
    fn past_hour_of_a_project(
        &self,
        project_id: &str,
        nodes: &[Uuid],
        links: &[String],
    ) -> Result<streamlib_runtime_client_contract::local_api_wire_contract::ReadPastHourToolResult>
    {
        self.engine.past_hour_of_a_project(project_id, nodes, links)
    }
    fn what_ran_in_the_tick(
        &self,
        project_id: &str,
        tick: i64,
        beat_epoch: u64,
    ) -> Result<streamlib_runtime_client_contract::local_api_wire_contract::ReadProjectTickToolResult>
    {
        self.engine
            .what_ran_in_the_tick(project_id, tick, beat_epoch)
    }
    fn contents_of_a_node(
        &self,
        project_id: &str,
        node: Uuid,
    ) -> Result<
        streamlib_runtime_client_contract::local_api_wire_contract::ReadNodeContentsToolResult,
    > {
        self.engine.contents_of_a_node(project_id, node)
    }
    fn node_catalog_of_the_comp_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Vec<NodeDescriptor>> {
        self.engine
            .node_catalog_of_the_comp_a_call_names(project_id)
    }
    fn node_types_described_in_the_interpreter_of_the_project_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<Vec<NodeDescriptor>> {
        self.engine
            .node_types_described_in_the_interpreter_of_the_project_a_call_names(project_id)
    }
    fn node_types_installed_modules_declare_in_the_comp_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<
        Vec<(
            NodeDescriptor,
            streamlib::sdk::nodes::InstalledModuleOfANodeType,
        )>,
    > {
        self.engine
            .node_types_installed_modules_declare_in_the_comp_a_call_names(project_id)
    }
    fn pin_conversions_of_the_comp_a_call_names(
        &self,
        project_id: &str,
    ) -> Result<std::sync::Arc<[streamlib::sdk::descriptors::PinConversion]>> {
        self.engine
            .pin_conversions_of_the_comp_a_call_names(project_id)
    }
    fn run_a_graph_generator_in_the_interpreter_of_the_comp_a_call_names(
        &self,
        project_id: &str,
        generator: &str,
        fragment_name: Option<&str>,
        promoted_settings: &serde_json::Map<String, Value>,
    ) -> Result<Value> {
        self.engine
            .run_a_graph_generator_in_the_interpreter_of_the_comp_a_call_names(
                project_id,
                generator,
                fragment_name,
                promoted_settings,
            )
    }
    fn ids_of_the_loaded_projects(&self) -> Vec<String> {
        self.engine.ids_of_the_loaded_projects()
    }
    fn open_project(&self, request: ProjectOpenOrReloadRequest) -> Result<ProjectActionQueued> {
        let project_id = request
            .project_directory
            .file_name()
            .expect("the test names a project folder")
            .to_string_lossy()
            .into_owned();
        self.engine
            .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
                self.project_directory.path(),
                &project_id,
            ))?;
        Ok(ProjectActionQueued {
            action_id: ACTION_ID_THE_EMPTY_PROJECT_RUN_ANSWERS.to_string(),
            project_directory: request.project_directory,
        })
    }
    fn reload_project(&self, request: ProjectOpenOrReloadRequest) -> Result<ProjectActionQueued> {
        self.open_project(request)
    }
    fn close_project(&self, project_directory: &Path) -> Result<ProjectActionQueued> {
        OperationsOnTheProjectsLoadedInThisRuntime::close_project(
            self.engine.as_ref(),
            project_directory,
        )
    }
    fn make_the_projects_venv_current(
        &self,
        project_directory: &Path,
    ) -> Result<ProjectActionQueued> {
        OperationsOnTheProjectsLoadedInThisRuntime::make_the_projects_venv_current(
            self.engine.as_ref(),
            project_directory,
        )
    }
    fn create_project(
        &self,
        request: streamlib::sdk::runtime::CreateProjectRequest,
    ) -> Result<streamlib::sdk::runtime::ProjectCreationQueued> {
        self.engine.create_project(request)
    }
    fn list_samples(
        &self,
    ) -> streamlib_runtime_client_contract::local_api_wire_contract::ListSamplesToolResult {
        self.engine.list_samples()
    }
    fn describe_project_action(
        &self,
        action_id: &str,
    ) -> Result<streamlib::sdk::runtime::ProjectLifecycleAction> {
        self.engine.describe_project_action(action_id)
    }
    fn cancel_project_action(
        &self,
        action_id: &str,
    ) -> Result<streamlib::sdk::runtime::ProjectLifecycleAction> {
        self.engine.cancel_project_action(action_id)
    }
    fn project_actions_under_way(&self) -> Vec<streamlib::sdk::runtime::ProjectLifecycleAction> {
        self.engine.project_actions_under_way()
    }
    fn listen_for_each_project_action_change(&self) -> tokio::sync::broadcast::Receiver<String> {
        self.engine.listen_for_each_project_action_change()
    }
    fn forget_the_comp_of_a_deleted_comp_asset(
        &self,
        project: Uuid,
        comp_asset: Uuid,
    ) -> Result<Option<String>> {
        self.engine
            .forget_the_comp_of_a_deleted_comp_asset(project, comp_asset)
    }
    fn remove_project(&self, project_directory: &Path) -> Result<ProjectActionQueued> {
        OperationsOnTheProjectsLoadedInThisRuntime::remove_project(
            self.engine.as_ref(),
            project_directory,
        )
    }
    fn delete_project(&self, project_directory: &Path) -> Result<ProjectActionQueued> {
        OperationsOnTheProjectsLoadedInThisRuntime::delete_project(
            self.engine.as_ref(),
            project_directory,
        )
    }
    fn show_the_comp_of_a_comp_asset_under(
        &self,
        project: uuid::Uuid,
        comp_asset: uuid::Uuid,
        display_name: &str,
    ) -> Option<String> {
        OperationsOnTheProjectsLoadedInThisRuntime::show_the_comp_of_a_comp_asset_under(
            self.engine.as_ref(),
            project,
            comp_asset,
            display_name,
        )
    }
    fn load_the_comp_of_a_created_comp_asset(
        &self,
        project_directory: &Path,
        comp_asset: uuid::Uuid,
    ) -> Option<ProjectActionQueued> {
        OperationsOnTheProjectsLoadedInThisRuntime::load_the_comp_of_a_created_comp_asset(
            self.engine.as_ref(),
            project_directory,
            comp_asset,
        )
    }
    fn bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places(
        &self,
        project_directory: &Path,
    ) -> Option<ProjectActionQueued> {
        OperationsOnTheProjectsLoadedInThisRuntime::bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places(
            self.engine.as_ref(),
            project_directory,
        )
    }
    fn the_projects_to_read_or_edit(
        &self,
        project_ids: &[String],
    ) -> Result<streamlib::sdk::runtime::ProjectsToReadOrEdit<'_>> {
        OperationsOnTheProjectsLoadedInThisRuntime::the_projects_to_read_or_edit(
            self.engine.as_ref(),
            project_ids,
        )
    }
    fn list_open_projects(&self) -> Vec<OpenProjectListing> {
        OperationsOnTheProjectsLoadedInThisRuntime::list_open_projects(self.engine.as_ref())
    }
    fn the_project_is_open_once_its_queued_actions_run(
        &self,
        project_directory: &std::path::Path,
    ) -> bool {
        OperationsOnTheProjectsLoadedInThisRuntime::the_project_is_open_once_its_queued_actions_run(
            self.engine.as_ref(),
            project_directory,
        )
    }
    fn set_project_clock_scale(
        &self,
        project_id: &str,
        scale: f64,
    ) -> Result<streamlib::sdk::context::ProjectClockReading> {
        OperationsOnTheProjectsLoadedInThisRuntime::set_project_clock_scale(
            self.engine.as_ref(),
            project_id,
            scale,
        )
    }
    fn set_project_time_held(&self, project_id: &str, held: bool) -> Result<()> {
        OperationsOnTheProjectsLoadedInThisRuntime::set_project_time_held(
            self.engine.as_ref(),
            project_id,
            held,
        )
    }
    fn report_presentation(
        &self,
        project_id: &str,
        presenter: &str,
        presentation: streamlib::sdk::context::PresentationReported,
    ) -> Result<streamlib_runtime_client_contract::local_api_wire_contract::BeatAsAPresenterFindsIt>
    {
        OperationsOnTheProjectsLoadedInThisRuntime::report_presentation(
            self.engine.as_ref(),
            project_id,
            presenter,
            presentation,
        )
    }
    fn start_recording(
        &self,
        project_id: &str,
        seconds: Option<u32>,
        graphics_work: GraphicsWorkToCount,
    ) -> Result<streamlib_runtime_client_contract::local_api_wire_contract::StartRecordingToolResult>
    {
        OperationsOnTheProjectsLoadedInThisRuntime::start_recording(
            self.engine.as_ref(),
            project_id,
            seconds,
            graphics_work,
        )
    }
    fn stop_recording(
        &self,
        recording_id: &str,
    ) -> Result<streamlib_runtime_client_contract::local_api_wire_contract::StopRecordingToolResult>
    {
        OperationsOnTheProjectsLoadedInThisRuntime::stop_recording(
            self.engine.as_ref(),
            recording_id,
        )
    }
    fn add_a_marker_to_the_recording(
        &self,
        recording_id: &str,
        name: &str,
        author: &streamlib_project_repository::ProjectTransactionAuthor,
    ) -> Result<
        streamlib_runtime_client_contract::local_api_wire_contract::AddRecordingMarkerToolResult,
    > {
        OperationsOnTheProjectsLoadedInThisRuntime::add_a_marker_to_the_recording(
            &*self.engine,
            recording_id,
            name,
            author,
        )
    }
    fn record_an_edit_of_the_project_in(
        &self,
        project_directory: &std::path::Path,
        words: &str,
        author: &streamlib_project_repository::ProjectTransactionAuthor,
        took_effect_at: std::time::Instant,
    ) {
        OperationsOnTheProjectsLoadedInThisRuntime::record_an_edit_of_the_project_in(
            &*self.engine,
            project_directory,
            words,
            author,
            took_effect_at,
        );
    }
    fn saved_performance_recordings(
        &self,
    ) -> Result<Arc<streamlib::sdk::runtime::SavedPerformanceRecordings>> {
        OperationsOnTheProjectsLoadedInThisRuntime::saved_performance_recordings(
            self.engine.as_ref(),
        )
    }
    fn lock_the_python_requirements_of_the_project_in(
        &self,
        project_directory: &Path,
    ) -> std::result::Result<(), String> {
        OperationsOnTheProjectsLoadedInThisRuntime::lock_the_python_requirements_of_the_project_in(
            self.engine.as_ref(),
            project_directory,
        )
    }
    fn the_core_nodes_project_directory_this_runtime_carries(&self) -> Option<PathBuf> {
        OperationsOnTheProjectsLoadedInThisRuntime::the_core_nodes_project_directory_this_runtime_carries(
            self.engine.as_ref(),
        )
    }
    fn the_core_project_history_directory(&self) -> Option<PathBuf> {
        OperationsOnTheProjectsLoadedInThisRuntime::the_core_project_history_directory(
            self.engine.as_ref(),
        )
    }
    fn record_first_party_package_moves_in(
        &self,
        history: Arc<dyn streamlib::sdk::runtime::ProjectHistoryRecordingFirstPartyPackageMoves>,
    ) {
        OperationsOnTheProjectsLoadedInThisRuntime::record_first_party_package_moves_in(
            self.engine.as_ref(),
            history,
        )
    }
    fn check_a_projects_extension_code(
        &self,
        project_directory: &Path,
        paths: Option<&[String]>,
    ) -> streamlib::sdk::runtime::ExtensionCodeCheck {
        OperationsOnTheProjectsLoadedInThisRuntime::check_a_projects_extension_code(
            self.engine.as_ref(),
            project_directory,
            paths,
        )
    }
    fn a_template_from_the_extension_sdk_kit(
        &self,
        project_directory: &Path,
        template_file: &str,
    ) -> std::result::Result<streamlib::sdk::runtime::ExtensionSdkKitTemplate, String> {
        OperationsOnTheProjectsLoadedInThisRuntime::a_template_from_the_extension_sdk_kit(
            self.engine.as_ref(),
            project_directory,
            template_file,
        )
    }
}

/// A run of the project in the folder `project_folder_name`, which
/// [`AnEngineWhoseRunLoadsAnEmptyProjectWithoutStartingIt`] loads as the project
/// of that id.
fn a_run_request_of_the_project_in(project_folder_name: &str) -> Value {
    json!({ "project_directory": format!("/home/someone/projects/{project_folder_name}") })
}

/// A project run over a `/mcp/stdio` connection outlives it: dropping the
/// connection — a killed CLI, a closed terminal, an MCP host quitting —
/// unloads nothing, and a new connection lists the project running.
#[tokio::test(flavor = "multi_thread")]
async fn a_stream_run_over_an_mcp_stdio_connection_outlives_it_and_lists_running() {
    let runtime = Arc::new(AnEngineWhoseRunLoadsAnEmptyProjectWithoutStartingIt::new());
    let engine = Arc::clone(&runtime.engine);
    let served = LocalApiServedOnAFreshSocket::over(runtime);
    let client = rmcp_client_over_the_upgraded_stream(&served).await;

    let run = tool_answer(
        &tool_call_over_the_connection(
            &client,
            "open_project",
            a_run_request_of_the_project_in("camera"),
        )
        .await,
    )
    .expect("the run is answered");
    assert_eq!(
        run,
        json!({
            "action": ACTION_ID_THE_EMPTY_PROJECT_RUN_ANSWERS,
            "project_directory": "/home/someone/projects/camera",
        })
    );

    drop(client);
    tokio::time::sleep(Duration::from_millis(500)).await;

    assert_eq!(engine.ids_of_the_loaded_projects(), ["camera"]);
    let next_session = rmcp_client_over_the_upgraded_stream(&served).await;
    let listed = tool_answer(
        &tool_call_over_the_connection(&next_session, "list_open_projects", json!({})).await,
    )
    .expect("list_open_projects answers");
    assert_eq!(listed["projects"][0]["project_id"], "camera", "{listed}");
    assert_eq!(listed["projects"][0]["state"], "running", "{listed}");
}

/// Stopping the local API ends every upgraded connection and unloads no
/// project run over one.
#[tokio::test(flavor = "multi_thread")]
async fn a_stream_run_over_an_mcp_stdio_connection_outlives_the_local_api_stopping() {
    let runtime = Arc::new(AnEngineWhoseRunLoadsAnEmptyProjectWithoutStartingIt::new());
    let engine = Arc::clone(&runtime.engine);
    let mut served = LocalApiServedOnAFreshSocket::over(runtime);
    let client = rmcp_client_over_the_upgraded_stream(&served).await;
    tool_answer(
        &tool_call_over_the_connection(
            &client,
            "open_project",
            a_run_request_of_the_project_in("camera"),
        )
        .await,
    )
    .expect("the run is answered");

    served.stop_serving();
    tokio::time::sleep(Duration::from_millis(500)).await;

    assert_eq!(engine.ids_of_the_loaded_projects(), ["camera"]);
    drop(client);
}
