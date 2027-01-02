// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;
use tasks_ended_when_let_go::EndedWhenLetGo;

use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};

use crate::core::compiler::Compiler;
use crate::core::compiler::compiler_ops::node_interpreter_spawn_host::LoadedProjectAHelperProcessBelongsTo;
use crate::core::context::{
    CaptureDeviceAccessPrompting, LoadedProjectARuntimeContextBelongsTo, RuntimeContext,
};
use crate::core::graph::cast_exposed_name_to_url_safe;
use crate::core::graph::graph_snapshot::GraphOnlyNodesAsDrawn;
use crate::core::graph::input_values::{
    LiveInputValuesKeptInTheProjectStore, LiveInputValuesOfAProject,
};
use crate::core::json_schema::ConfigNodeReferenceEdgeOnTheWire;
use crate::core::live_performance::LivePerformanceOfOneProject;
use crate::core::logging::{ProjectLogRouteEntry, the_project_log_route_entry_of_this_thread};
use crate::core::nodes::NodeTypesOneProjectResolves;
use crate::core::performance_recording::PerformanceRecorderOfOneProject;
use crate::core::pubsub::{EventListener, LoadedProjectIdentity, PUBSUB, RuntimeEvent, topics};
use crate::core::runtime::node_interpreters::node_interpreter_launch_record::NodeInterpreterLaunchRecordOfOneProject;
use crate::core::runtime::projects_loaded_in_this_runtime::graph_change_listener::GraphChangeListener;
use crate::core::runtime::projects_loaded_in_this_runtime::project_actions_of_this_runtime::LoadedProjectHolding;
use crate::core::runtime::projects_loaded_in_this_runtime::project_step_coordinator::{
    ProjectStepCoordinatorOfOneProject, StepLedgerReading,
};
use crate::core::runtime::runtime::EngineResourcesSharedByEveryProject;
use crate::core::runtime::{
    ProjectEnvironment, ProjectLocation, RuntimeStatus, ShutdownEscalationOfOneProject,
    TeardownProgressNoteOfOneProject,
};
use crate::core::{Error, Result};

mod contents_edit_of_a_running_node;
mod contents_of_a_node;
mod input_values_set_live;
mod live_graph_edits;
pub(crate) use live_graph_edits::InputValueSetOnANode;
mod live_input_values_at_load;
mod live_performance_measured;
mod node_reports_and_link_states_told;
mod pictures_finished_lately;
pub use pictures_finished_lately::FinishedPicturesLastSent;
mod project_time_hold;
mod shutdown_and_teardown;
mod start_and_stop;
mod tasks_ended_when_let_go;

pub(in crate::core::runtime) use live_graph_edits::{
    SavedValuesOfAKeptNode, set_the_saved_values_of_each_kept_node_and_hand_them_over,
};

/// A loaded project's process-unique tag: non-zero, never reused in one
/// process, so it tells two projects apart where several runtimes each load a
/// project of the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LoadedProjectTag(NonZeroU32);

impl LoadedProjectTag {
    /// A tag no project of this process has carried; refused once every tag
    /// has been handed out, rather than reusing one.
    pub fn next_in_this_process() -> Result<Self> {
        static NEXT_LOADED_PROJECT_TAG: AtomicU32 = AtomicU32::new(1);
        NEXT_LOADED_PROJECT_TAG
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |tag| {
                tag.checked_add(1)
            })
            .ok()
            .and_then(NonZeroU32::new)
            .map(Self)
            .ok_or_else(|| {
                Error::Runtime(
                    "no project can be loaded: every loaded-project tag of this process has been \
                     handed out"
                        .to_string(),
                )
            })
    }

    /// The tag numbered `tag`, for a test that names its project's tag.
    #[cfg(test)]
    pub(crate) fn numbered_for_a_test(tag: u32) -> Self {
        Self(NonZeroU32::new(tag).expect("a test's project tag is non-zero"))
    }

    /// The tag's value.
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

impl std::fmt::Display for LoadedProjectTag {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// One comp loaded in a [`Runner`](crate::core::runtime::Runner): its own graph and
/// compiler, status, graph-change listener, runtime context, node types,
/// shutdown and log, under the engine's shared resources.
pub struct LoadedProjectInThisRuntime {
    /// This project's identity, project directory, shutdown escalation,
    /// teardown progress note and log route — the one value every runtime
    /// context of this project is handed.
    this_projects_identity_and_handles: Arc<LoadedProjectARuntimeContextBelongsTo>,
    engine_resources_shared_by_every_project: Arc<EngineResourcesSharedByEveryProject>,
    pub(crate) compiler: Arc<Compiler>,
    /// This project's runtime context, made at its start and cleared at its stop.
    pub(crate) runtime_context: Arc<Mutex<Option<Arc<RuntimeContext>>>>,
    pub(crate) status: Arc<Mutex<RuntimeStatus>>,
    /// Subscribed to this project's topic only; held so the subscription lives
    /// as long as the project.
    _graph_change_listener: Arc<Mutex<dyn EventListener>>,
    pub(crate) node_interpreter_launch_record: Arc<NodeInterpreterLaunchRecordOfOneProject>,
    node_types_this_project_resolves: Arc<NodeTypesOneProjectResolves>,
    /// The fragment, variable and interface nodes, and what they resolved to, of the
    /// graph this comp runs, so `graph` renders them as drawn.
    pub(in crate::core::runtime) graph_only_nodes_as_drawn: Mutex<GraphOnlyNodesAsDrawn>,
    /// Held by the one writer whose graph edits are open on this project, from the moment they
    /// open until they close, so two writers' edits never interleave in one commit.
    pub(in crate::core::runtime) one_writer_of_the_graph_at_a_time: Arc<tokio::sync::Mutex<()>>,
    /// The thread that opened the batch of graph edits open on this project, if one is, which a
    /// start or a stop on it would wait for itself on.
    pub(in crate::core::runtime) thread_holding_a_graph_edit_batch:
        Mutex<Option<std::thread::ThreadId>>,
    /// Whether it is held from its document — its graph there to read and edit, nothing
    /// running — because it failed before or at its start, until its next start, or because
    /// its project is closed or still being prepared and it is held to be read or edited alone.
    is_held_from_its_document: AtomicBool,
    /// The task that starts this project again by itself while its start was refused, until a
    /// start lands or nothing is left to start; `None` before its first refusal. Ended with the
    /// project, or when a later refusal hands it another.
    start_again_after_its_refusal: Mutex<Option<EndedWhenLetGo>>,
    /// How long this project's teardown has before its watchdog abandons it.
    teardown_watchdog_budget: Duration,
    /// Held for the whole of a start or a stop, so a stop that lands while
    /// the project starts waits for the start rather than missing its context.
    one_start_or_stop_at_a_time: Mutex<()>,
    /// Held across each change of an input's value, live or saved, from its check to its
    /// announcement, so the values each helper and island holds, the live values `graph`
    /// renders and the order the changes are announced in all end on the last change made; a
    /// connect holds it while it judges and makes its link, so a type choice a set puts back
    /// never meets a link made under the choice it replaced.
    pub(in crate::core::runtime) one_input_value_change_at_a_time: Arc<Mutex<()>>,
    /// Set by the one request that starts this project's shutdown thread.
    shutdown_thread_started: AtomicBool,
    /// The started shutdown thread, which the engine takes over where the
    /// project's watchdog abandons it.
    shutdown_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// The step barrier while a stepped project runs.
    step_coordinator: Mutex<Option<ProjectStepCoordinatorOfOneProject>>,
    /// Set by whichever of the shutdown thread and the watchdog ends this
    /// project first.
    end_claimed: AtomicBool,
    the_end_of_this_project: Arc<TheEndOfOneLoadedProject>,
    /// This project, for the shutdown thread a `&self` request starts.
    this_project: Weak<Self>,
    /// Whether the runtime records this project or it lives with its host
    /// process.
    holding: LoadedProjectHolding,
    /// The label the project is shown under, which a rename replaces.
    display_name: RwLock<String>,
    /// The project and comp asset the project is.
    project_location: ProjectLocation,
    /// Whether its project time is held, which every clock it starts on takes; held across a
    /// change of it and the start that applies it to the clock it starts on.
    project_time_held: Mutex<bool>,
    /// The task that hands each node what a Value wire into one of its settings carried, or
    /// the setting's own value once its wire is taken off, while the project is started.
    pub(in crate::core::runtime) hand_over_of_what_wires_into_settings_carry:
        Mutex<Option<tokio::task::JoinHandle<()>>>,
    live_performance: LivePerformanceOfOneProject,
    /// The task that measures `live_performance` as each second ends, while the project is started.
    measuring_its_live_performance: Mutex<Option<EndedWhenLetGo>>,
    /// The task that tells clients of what its nodes report and its links' states, while the project
    /// is started.
    telling_of_its_node_reports_and_link_states: Mutex<Option<EndedWhenLetGo>>,
}

/// What a loaded project is keyed by and shown as: its id, its display name,
/// and the project and comp asset it is.
pub(crate) struct LoadedProjectNaming {
    pub(crate) project_id: String,
    pub(crate) display_name: String,
    pub(crate) project_location: ProjectLocation,
}

/// How a loaded project ended, and the wait for it. Held apart from the project
/// so the thread that ends it signals the end after letting go of the project:
/// a waiter that wakes then holds the last reference, and the engine's final
/// drop never runs on a detached thread.
#[derive(Default)]
struct TheEndOfOneLoadedProject {
    how_it_ended: Mutex<Option<HowALoadedProjectEnded>>,
    has_ended: parking_lot::Condvar,
}

impl TheEndOfOneLoadedProject {
    fn mark(&self, how_it_ended: HowALoadedProjectEnded) {
        *self.how_it_ended.lock() = Some(how_it_ended);
        self.has_ended.notify_all();
    }

    fn is_recorded(&self) -> bool {
        self.how_it_ended.lock().is_some()
    }
}

/// A project taken out of the project table, kept by the engine until its end is
/// recorded so a wait for every project's end sees the project between the two.
/// The project is held weakly: the thread ending it still lets go of it before
/// it records the end.
pub(crate) struct LoadedProjectOutOfTheTableUntilItsEndIsRecorded {
    project: Weak<LoadedProjectInThisRuntime>,
    the_end_of_this_project: Arc<TheEndOfOneLoadedProject>,
}

impl LoadedProjectOutOfTheTableUntilItsEndIsRecorded {
    /// `project`, as it leaves the project table.
    pub(crate) fn leaving_the_table(project: &Arc<LoadedProjectInThisRuntime>) -> Self {
        Self {
            project: Arc::downgrade(project),
            the_end_of_this_project: Arc::clone(&project.the_end_of_this_project),
        }
    }

    /// Whether the project's end is recorded.
    pub(crate) fn has_its_end_recorded(&self) -> bool {
        self.the_end_of_this_project.is_recorded()
    }

    /// The project, while anything still holds it.
    pub(crate) fn project_while_anything_still_holds_it(
        &self,
    ) -> Option<Arc<LoadedProjectInThisRuntime>> {
        self.project.upgrade()
    }
}

/// How a loaded project ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HowALoadedProjectEnded {
    Stopped,
    /// Its teardown finished, reporting the failure it met.
    StoppedReportingAFailure(String),
    /// Its teardown outlived its watchdog: its helper process groups were
    /// killed, its teardown thread abandoned, and it was unloaded.
    AbandonedByItsTeardownWatchdog {
        /// What the teardown was still waiting on when the watchdog fired.
        what_its_teardown_was_waiting_on: String,
    },
}

impl LoadedProjectInThisRuntime {
    pub(crate) fn new(
        engine_resources_shared_by_every_project: Arc<EngineResourcesSharedByEveryProject>,
        naming: LoadedProjectNaming,
        project_directory: PathBuf,
        project_environment: Option<ProjectEnvironment>,
        capture_device_access_prompting: CaptureDeviceAccessPrompting,
        teardown_watchdog_budget: Duration,
        holding: LoadedProjectHolding,
        project_time_held: bool,
    ) -> Result<Arc<Self>> {
        let LoadedProjectNaming {
            project_id,
            display_name,
            project_location,
        } = naming;
        let project_tag = LoadedProjectTag::next_in_this_process()?;
        let resolved_project_directory =
            resolve_every_link_in(&project_directory).unwrap_or_else(|_| project_directory.clone());
        let action_that_loads_it = the_project_log_route_entry_of_this_thread().filter(|entry| {
            entry.route().project_directory() == Some(resolved_project_directory.as_path())
                && entry.runtime_id()
                    == engine_resources_shared_by_every_project.runtime_id.as_str()
                && entry
                    .project_id()
                    .is_none_or(|entered_for| entered_for == project_id.as_str())
        });
        let log_route = ProjectLogRouteEntry::for_a_comp_of_the_project_in(
            &project_directory,
            engine_resources_shared_by_every_project.runtime_id.as_str(),
            &project_id,
            action_that_loads_it
                .as_ref()
                .and_then(|entry| entry.action_id()),
        );
        let performance_recorder = engine_resources_shared_by_every_project
            .performance_recordings
            .recorder_of_the_project(&project_id);
        log_route.record_its_lines_with(Arc::clone(&performance_recorder));
        let _entered_this_projects_log_route = log_route.enter_on_this_thread();
        let loaded_project_identity = LoadedProjectIdentity {
            runtime_id: engine_resources_shared_by_every_project
                .runtime_id
                .to_string(),
            project_id: project_id.clone(),
            project_tag,
        };
        let node_types_this_project_resolves = Arc::new(NodeTypesOneProjectResolves::new());
        let compiler = Arc::new(Compiler::new_of_a_project(
            Arc::clone(&node_types_this_project_resolves),
            LiveInputValuesOfAProject::mirrored_into(
                LiveInputValuesKeptInTheProjectStore::of_the_project_at(
                    Arc::clone(
                        &engine_resources_shared_by_every_project
                            .project_stores_open_in_this_runtime,
                    ),
                    Arc::from(project_directory.as_path()),
                ),
            ),
        ));
        compiler.scope(|graph, _tx| graph.set_loaded_project_id(project_id.clone()));
        let runtime_context = Arc::new(Mutex::new(None));
        let status = Arc::new(Mutex::new(RuntimeStatus::Initial));
        let graph_change_listener: Arc<Mutex<dyn EventListener>> =
            Arc::new(Mutex::new(GraphChangeListener::new(
                Arc::clone(&status),
                Arc::clone(&runtime_context),
                Arc::clone(&compiler),
            )));
        PUBSUB.subscribe(
            &topics::loaded_project(&loaded_project_identity),
            Arc::clone(&graph_change_listener),
        )?;
        tracing::info!(
            "Loading the project `{project_id}` from {}",
            project_directory.display()
        );

        let shutdown_escalation = ShutdownEscalationOfOneProject::default();
        Ok(Arc::new_cyclic(|this_project| Self {
            this_projects_identity_and_handles: Arc::new(LoadedProjectARuntimeContextBelongsTo {
                identity: loaded_project_identity.clone(),
                project_directory: Arc::from(project_directory.as_path()),
                shutdown_escalation: shutdown_escalation.clone(),
                teardown_progress_note: TeardownProgressNoteOfOneProject::default(),
                log_route: Arc::clone(&log_route),
                capture_device_access_prompting,
                function_node_states:
                    Self::the_function_node_states_of_the_project_kept_in_its_store(
                        &engine_resources_shared_by_every_project,
                        &project_id,
                        &project_directory,
                    ),
                project_stores: Arc::clone(
                    &engine_resources_shared_by_every_project.project_stores_open_in_this_runtime,
                ),
                performance_recorder,
            }),
            node_interpreter_launch_record: Arc::new(NodeInterpreterLaunchRecordOfOneProject::new(
                loaded_project_identity.clone(),
                Arc::from(project_directory.as_path()),
                project_environment,
                Arc::clone(&node_types_this_project_resolves),
                LoadedProjectAHelperProcessBelongsTo {
                    project_tag,
                    shutdown_escalation: shutdown_escalation.clone(),
                    kernel_builds_left_running: Arc::clone(
                        &engine_resources_shared_by_every_project.kernel_builds_left_running,
                    ),
                },
            )),
            node_types_this_project_resolves,
            graph_only_nodes_as_drawn: Mutex::new(GraphOnlyNodesAsDrawn::default()),
            one_writer_of_the_graph_at_a_time: Arc::new(tokio::sync::Mutex::new(())),
            thread_holding_a_graph_edit_batch: Mutex::new(None),
            is_held_from_its_document: AtomicBool::new(false),
            start_again_after_its_refusal: Mutex::new(None),
            hand_over_of_what_wires_into_settings_carry: Mutex::new(None),
            live_performance: LivePerformanceOfOneProject::default(),
            measuring_its_live_performance: Mutex::new(None),
            telling_of_its_node_reports_and_link_states: Mutex::new(None),
            engine_resources_shared_by_every_project,
            compiler,
            runtime_context,
            status,
            _graph_change_listener: graph_change_listener,
            teardown_watchdog_budget,
            one_start_or_stop_at_a_time: Mutex::new(()),
            one_input_value_change_at_a_time: Arc::default(),
            shutdown_thread_started: AtomicBool::new(false),
            shutdown_thread: Mutex::new(None),
            step_coordinator: Mutex::new(None),
            end_claimed: AtomicBool::new(false),
            the_end_of_this_project: Arc::default(),
            this_project: this_project.clone(),
            holding,
            display_name: RwLock::new(display_name),
            project_location,
            project_time_held: Mutex::new(project_time_held),
        }))
    }

    // =========================================================================
    // Identity
    // =========================================================================

    /// The project's id, its key in the project table and its address.
    pub fn project_id(&self) -> &str {
        &self.this_projects_identity_and_handles.identity.project_id
    }

    /// The label the project is shown under.
    pub fn display_name(&self) -> String {
        self.display_name.read().clone()
    }

    /// Show the project under `display_name` from now on.
    pub(crate) fn rename(&self, display_name: String) {
        self.compiler
            .scope(|graph, _tx| graph.set_comp_display_name(Some(display_name.clone())));
        *self.display_name.write() = display_name;
    }

    /// The project and comp asset the comp is.
    pub fn project_location(&self) -> &ProjectLocation {
        &self.project_location
    }

    /// The function-node states the project `project_id` carries, each kept in its node's own
    /// keys of the store of the project at `project_directory`.
    fn the_function_node_states_of_the_project_kept_in_its_store(
        engine_resources_shared_by_every_project: &EngineResourcesSharedByEveryProject,
        project_id: &str,
        project_directory: &Path,
    ) -> Arc<crate::core::runtime::FunctionNodeStatesCarriedForOneProject> {
        let function_node_states = engine_resources_shared_by_every_project
            .function_node_states_carried_for_every_project
            .of_the_project(project_id);
        let project_stores = Arc::clone(
            &engine_resources_shared_by_every_project.project_stores_open_in_this_runtime,
        );
        let project_directory = project_directory.to_path_buf();
        function_node_states.keep_each_state_in(Arc::new(move |node_uuid| {
            Ok(crate::core::context::StoreScopedToThisNode::of_the_node(
                project_stores.the_store_of_the_project_at(&project_directory)?,
                node_uuid,
            ))
        }));
        function_node_states
    }

    pub fn project_directory(&self) -> &Path {
        &self.this_projects_identity_and_handles.project_directory
    }

    /// What records this project while a recording of it is under way.
    pub(super) fn performance_recorder(&self) -> &PerformanceRecorderOfOneProject {
        &self.this_projects_identity_and_handles.performance_recorder
    }

    pub fn project_environment(&self) -> Option<&ProjectEnvironment> {
        self.node_interpreter_launch_record.project_environment()
    }

    /// The project's process-unique tag.
    pub fn project_tag(&self) -> LoadedProjectTag {
        self.this_projects_identity_and_handles.identity.project_tag
    }

    /// Whether the runtime records this project or it lives with its host
    /// process.
    pub fn holding(&self) -> LoadedProjectHolding {
        self.holding
    }

    /// The active JSONL segment of the project's project log, `None` when it
    /// writes none.
    pub fn jsonl_log_path(&self) -> Option<&Path> {
        self.log_route().jsonl_log_path()
    }

    /// The entry the records this project's threads emit go through into its
    /// project's log.
    pub fn log_route(&self) -> &Arc<ProjectLogRouteEntry> {
        &self.this_projects_identity_and_handles.log_route
    }

    /// The runtime id, project name and tag this project publishes its events
    /// and registers its surfaces under.
    pub fn loaded_project_identity(&self) -> &LoadedProjectIdentity {
        &self.this_projects_identity_and_handles.identity
    }

    /// How far this project's own shutdown has gone.
    pub fn this_projects_shutdown_escalation(&self) -> &ShutdownEscalationOfOneProject {
        &self.this_projects_identity_and_handles.shutdown_escalation
    }

    /// What this project's teardown is waiting on, read by its watchdog.
    pub(in crate::core::runtime) fn teardown_progress_note(
        &self,
    ) -> &TeardownProgressNoteOfOneProject {
        &self
            .this_projects_identity_and_handles
            .teardown_progress_note
    }

    /// The owner every surface this project registers with the engine's
    /// surface-sharing service is registered and released under.
    fn surface_owner_key(&self) -> String {
        self.loaded_project_identity().to_string()
    }

    /// The node types this project resolves: the native ones, then the ones
    /// described in its own interpreter.
    pub fn node_types_this_project_resolves(&self) -> &Arc<NodeTypesOneProjectResolves> {
        &self.node_types_this_project_resolves
    }

    pub(crate) fn engine_resources_shared_by_every_project(
        &self,
    ) -> &Arc<EngineResourcesSharedByEveryProject> {
        &self.engine_resources_shared_by_every_project
    }

    /// This project's step ledger as it stands: each node's step progress and
    /// each link's bags.
    pub(crate) fn step_ledger_reading(&self) -> StepLedgerReading {
        self.compiler.scope_reading(StepLedgerReading::read_off)
    }

    pub(in crate::core::runtime) fn publish_on_this_projects_topic(&self, event: RuntimeEvent) {
        self.loaded_project_identity()
            .publish_on_this_projects_topic(event);
    }

    /// This project, held for a task that runs an edit made from synchronous code.
    pub(in crate::core::runtime) fn this_project_held_for_a_task(
        &self,
    ) -> crate::core::Result<Arc<Self>> {
        self.this_project.upgrade().ok_or_else(|| {
            crate::core::Error::Runtime(format!(
                "project `{}` is no longer loaded",
                self.project_id()
            ))
        })
    }

    /// The lifecycle status of this project.
    pub fn status(&self) -> RuntimeStatus {
        *self.status.lock()
    }

    /// How many operations are logged on this comp's graph for its next commit to compile,
    /// for a test that proves an operation logs none.
    #[cfg(any(test, feature = "test-support"))]
    pub fn pending_operations_logged_for_a_test(&self) -> usize {
        self.compiler.logged_pending_operations().len()
    }

    /// How many nodes this comp's live graph holds.
    pub fn node_count(&self) -> usize {
        self.compiler
            .scope_reading(|graph| graph.traversal().v(()).iter().count())
    }

    /// This comp's running graph as drawn, the graph every edit and check reads: without what
    /// each node holds inside it, which no edit reads and a big scene lists tens of thousands of.
    pub fn to_json(&self) -> Result<serde_json::Value> {
        let mut rendered = self.the_running_graph_rendered();
        leave_out_what_each_node_holds(&mut rendered.nodes);
        the_json_of(&rendered)
    }

    /// This comp's running graph as drawn, each node with what it holds inside it, as `graph`
    /// answers it.
    pub fn to_json_with_what_each_node_holds(&self) -> Result<serde_json::Value> {
        the_json_of(&self.the_running_graph_rendered())
    }

    /// This comp's running graph, rendered as `graph` answers it.
    fn the_running_graph_rendered(&self) -> crate::core::json_schema::GraphResponse {
        #[cfg(any(test, feature = "test-support"))]
        crate::core::runtime::graph_renders_and_commits_counted_for_a_test::count_a_graph_render_of(
            self.loaded_project_identity(),
        );
        let machine_name = self
            .engine_resources_shared_by_every_project
            .machine_name
            .name()
            .to_string();
        let (
            mut graph_response,
            stateful_function_nodes_by_node_uuid,
            value_of_each_graph_input,
            comp_of_each_node,
        ) = self.compiler.scope(|graph, _tx| {
                let stateful_function_nodes_by_node_uuid: HashMap<uuid::Uuid, Vec<String>> =
                    graph
                        .traversal()
                        .v(())
                        .iter()
                        .filter(|node| {
                            crate::core::compiler::compiler_ops::function_node_island::is_a_stateful_function_node(graph, node)
                        })
                        .map(|node| {
                            (
                                node.node_uuid,
                                crate::core::compiler::compiler_ops::function_node_island::the_state_fields_of_a_function_node(
                                    graph,
                                    &node.node_type,
                                ),
                            )
                        })
                        .collect();
                let comp_of_each_node: HashMap<
                    String,
                    crate::core::graph::graph_fragment_flattening::RunningNodeOfAComp,
                > = graph
                    .traversal()
                    .v(())
                    .iter()
                    .filter_map(|node| {
                        graph
                            .the_comp_a_node_runs_in(node)
                            .map(|running| (node.display_name.clone(), running))
                    })
                    .collect();
                (
                    graph.to_graph_response(machine_name),
                    stateful_function_nodes_by_node_uuid,
                    the_value_of_each_graph_input(graph),
                    comp_of_each_node,
                )
            });
        graph_response.references = self.reference_edges_the_nodes_hold(&graph_response.nodes);
        self.render_the_state_of_each_stateful_function_node_into(
            &mut graph_response.nodes,
            &stateful_function_nodes_by_node_uuid,
        );
        self.graph_only_nodes_as_drawn
            .lock()
            .render_into_knowing_the_comp_of_each_node(&mut graph_response, &comp_of_each_node);
        if graph_response.project_root {
            render_each_link_of_one_comp_inside_its_placement(&mut graph_response);
        }
        render_the_value_of_each_graph_input_into(
            &mut graph_response.nodes,
            value_of_each_graph_input,
        );
        graph_response
    }

    /// Render, under each stateful function node's `function_node_state`
    /// component, each field of the state its project carries now for the
    /// state fields the node declares.
    fn render_the_state_of_each_stateful_function_node_into(
        &self,
        nodes: &mut [crate::core::json_schema::GraphNodeOutput],
        stateful_function_nodes_by_node_uuid: &HashMap<uuid::Uuid, Vec<String>>,
    ) {
        let function_node_states = &self.this_projects_identity_and_handles.function_node_states;
        for node in nodes {
            let Some(state) = node.id.parse::<uuid::Uuid>().ok().and_then(|node_uuid| {
                let state_fields = stateful_function_nodes_by_node_uuid.get(&node_uuid)?;
                function_node_states
                    .the_current_state_of(node_uuid)
                    .filter(|state| &state.state_fields == state_fields)
            }) else {
                continue;
            };
            let state_by_field: serde_json::Map<String, serde_json::Value> = state
                .state_fields
                .into_iter()
                .zip(state.state_values)
                .map(|(state_field, state_value)| (state_field, serde_json::json!(state_value)))
                .collect();
            node.components.function_node_state = Some(state_by_field);
        }
    }

    /// Every reference edge `nodes` hold, under the keys their types mark: in a node's config,
    /// else in its input values, where a connection input holds the node its wire brings. A key
    /// holding a malformed one renders none.
    fn reference_edges_the_nodes_hold(
        &self,
        nodes: &[crate::core::json_schema::GraphNodeOutput],
    ) -> Vec<ConfigNodeReferenceEdgeOnTheWire> {
        nodes
            .iter()
            .flat_map(|node| {
                let keys = crate::core::graph::config_keys_of_a_node_type_holding_a_node_reference(
                    &self.node_types_this_project_resolves,
                    &node.node_type,
                );
                let held_under_the_keys: serde_json::Map<String, serde_json::Value> = keys
                    .iter()
                    .filter_map(|key| {
                        node.input_values
                            .get(&key.config_key)
                            .map(|value| (key.config_key.clone(), value.clone()))
                    })
                    .collect();
                keys.into_iter()
                    .filter_map(|key| {
                        crate::core::graph::config_node_reference_edges_of_one_node(
                            &node.name,
                            &held_under_the_keys,
                            vec![key],
                        )
                        .ok()
                    })
                    .flatten()
                    .map(|reference| ConfigNodeReferenceEdgeOnTheWire {
                        referenced_node: cast_exposed_name_to_url_safe(
                            &reference.edge.referenced_node,
                        )
                        .map(std::borrow::Cow::into_owned)
                        .unwrap_or(reference.edge.referenced_node),
                        ..reference.edge
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

/// The message a caught panic carried, when it carried one as text.
pub(crate) fn what_a_panic_said(panic_payload: &(dyn std::any::Any + Send)) -> &str {
    panic_payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic_payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("a panic that carried no message")
}

/// What `graph` renders of one top-level `GraphInput`'s `value` input: the value it reads now,
/// set live, saved or nothing, and its saved value.
struct ValueOfAGraphInputRendered {
    current_value: Option<serde_json::Value>,
    saved_value: Option<serde_json::Value>,
}

fn the_json_of(rendered: &crate::core::json_schema::GraphResponse) -> Result<serde_json::Value> {
    serde_json::to_value(rendered)
        .map_err(|_| Error::GraphError("Unable to serialize graph".into()))
}

/// Take out of `nodes`, and of the nodes each comp and fragment among them holds, what each holds
/// inside it.
fn leave_out_what_each_node_holds(nodes: &mut [crate::core::json_schema::GraphNodeOutput]) {
    for node in nodes {
        node.components.contents = None;
        if let Some(fragment) = &mut node.fragment {
            leave_out_what_each_node_holds(&mut fragment.nodes);
        }
    }
}

/// What `graph` renders of the `value` input of each top-level `GraphInput` of `graph`, by node
/// UUID, running or not: the value it reads, a value set live over its saved one; of a bundle,
/// the object of the members it reads.
fn the_value_of_each_graph_input(
    graph: &crate::core::graph::Graph,
) -> HashMap<String, ValueOfAGraphInputRendered> {
    use crate::core::graph::graph_interface_resolution::GRAPH_INTERFACE_VALUE_PORT_NAME;
    use crate::core::graph::input_values::{ValuesABundleInputHolds, the_bundle_members_of};
    graph
        .every_graph_input()
        .filter_map(|node| {
            let port = node.input_port(GRAPH_INTERFACE_VALUE_PORT_NAME)?;
            let current_value = match the_bundle_members_of(port) {
                Some(members) => {
                    let live = graph
                        .live_input_values()
                        .value_of(node.node_uuid, &port.name);
                    ValuesABundleInputHolds {
                        live: live.as_ref(),
                        saved: node.input_values.get(&port.name),
                        input_default: port.pin_default.as_ref(),
                    }
                    .the_bundle_read(members)
                }
                None => crate::core::graph::input_values::the_value_an_input_reads(
                    graph,
                    node,
                    port,
                    &crate::core::graph::WhatTheLinksIntoAnInputFeed::default(),
                )
                .and_then(|read| read.value),
            }
            .filter(|value| !value.is_null());
            Some((
                node.node_uuid.to_string(),
                ValueOfAGraphInputRendered {
                    current_value,
                    saved_value: node.input_values.get(&port.name).cloned(),
                },
            ))
        })
        .collect()
}

/// Render the value of each `GraphInput`'s `value` input: the one it reads under its
/// `graph_interface` component, as `current_value`, and its saved one on its `value` input. An
/// open project's top-level comps run their own `GraphInput` nodes as a top level's, under their
/// own UUIDs, so each is rendered where its comp's placement draws it.
fn render_the_value_of_each_graph_input_into(
    nodes: &mut [crate::core::json_schema::GraphNodeOutput],
    mut value_of_each_graph_input: HashMap<String, ValueOfAGraphInputRendered>,
) {
    for node in nodes {
        if let Some(rendered) = value_of_each_graph_input.remove(&node.id) {
            render_the_value_of_a_graph_input_into(node, rendered);
        }
        for drawn in node
            .fragment
            .iter_mut()
            .flat_map(|fragment| fragment.nodes.iter_mut())
        {
            if let Some(rendered) = value_of_each_graph_input.remove(&drawn.id) {
                render_the_value_of_a_graph_input_into(drawn, rendered);
            }
        }
    }
}

/// Render `rendered` on the `GraphInput` `node`.
fn render_the_value_of_a_graph_input_into(
    node: &mut crate::core::json_schema::GraphNodeOutput,
    rendered: ValueOfAGraphInputRendered,
) {
    use crate::core::graph::graph_interface_resolution::{
        GRAPH_INPUT_VALUE_FORMER_NAME, GRAPH_INTERFACE_VALUE_PORT_NAME,
    };
    if let Some(graph_interface) = &mut node.components.graph_interface
        && let Some(current_value) = rendered.current_value
    {
        graph_interface.current_value = Some(current_value);
    }
    match &rendered.saved_value {
        Some(saved_value) => node.input_values.insert(
            GRAPH_INTERFACE_VALUE_PORT_NAME.to_string(),
            saved_value.clone(),
        ),
        None => node.input_values.remove(GRAPH_INTERFACE_VALUE_PORT_NAME),
    };
    node.input_values.remove(GRAPH_INPUT_VALUE_FORMER_NAME);
}

/// Render each link the open project's root draws between two nodes of one top-level comp, a
/// link set aside among them, inside that comp's placement, its ends named by their own names
/// in the comp, as the comp draws its own links.
fn render_each_link_of_one_comp_inside_its_placement(
    graph_response: &mut crate::core::json_schema::GraphResponse,
) {
    use crate::core::graph::graph_fragment_flattening::GRAPH_FRAGMENT_NODE_PATH_SEPARATOR;
    // The own name of each node of each placement, by the name it runs under in the project.
    let mut placement_and_own_name_of_each_running_name: HashMap<String, (usize, String)> =
        HashMap::new();
    for (placement_index, placement) in graph_response.nodes.iter().enumerate() {
        for drawn in placement
            .fragment
            .iter()
            .flat_map(|fragment| fragment.nodes.iter())
        {
            let running_name = format!(
                "{}{GRAPH_FRAGMENT_NODE_PATH_SEPARATOR}{}",
                placement.name, drawn.name
            );
            if let Ok(running_name) = cast_exposed_name_to_url_safe(&running_name) {
                placement_and_own_name_of_each_running_name.insert(
                    running_name.into_owned(),
                    (placement_index, drawn.name.clone()),
                );
            }
        }
    }
    let links = std::mem::take(&mut graph_response.links);
    for mut link in links {
        let ends = (
            placement_and_own_name_of_each_running_name.get(&link.source.node),
            placement_and_own_name_of_each_running_name.get(&link.target.node),
        );
        let (Some((source_placement, source)), Some((target_placement, target))) = ends else {
            graph_response.links.push(link);
            continue;
        };
        if source_placement != target_placement
            || graph_response.nodes[*source_placement].fragment.is_none()
        {
            graph_response.links.push(link);
            continue;
        }
        link.source.node.clone_from(source);
        link.target.node.clone_from(target);
        // Why it is set aside names each node of the comp by its own name, as the comp does.
        let placement_name = &graph_response.nodes[*source_placement].name;
        if let Some(why) = &mut link.error_reason {
            let mut running_under = vec![format!(
                "`{placement_name}{GRAPH_FRAGMENT_NODE_PATH_SEPARATOR}"
            )];
            if let Ok(cast) = cast_exposed_name_to_url_safe(placement_name) {
                running_under.push(format!(
                    "`{cast}{}",
                    crate::core::graph::EXPOSED_NAME_REPLACEMENT_CHARACTER
                ));
            }
            for prefix in running_under {
                *why = why.replace(&prefix, "`");
            }
        }
        let Some(fragment) = graph_response.nodes[*source_placement].fragment.as_mut() else {
            continue;
        };
        fragment.links.push(link);
    }
}
