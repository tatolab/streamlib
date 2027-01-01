// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;

use uuid::Uuid;

use super::LoadedProjectInThisRuntime;
use super::tasks_ended_when_let_go::EndedWhenLetGo;
use crate::core::compiler::PendingOperation;
use crate::core::compiler::compiler_ops::function_node_island::{
    hand_each_reader_an_island_evaluating_the_nodes_again_when_it_changed,
    runs_inside_the_read_of_each_node_it_feeds,
};
use crate::core::compiler::compiler_ops::unlinked_input_values_delivery::deliver_the_unlinked_input_values_of_each_node;
use crate::core::context::{
    GpuContext, RuntimeContext, ProjectClock, ProjectClockReading, ProjectClockSpec,
    platform_audio_clock_for_one_stream,
};
use crate::core::error::PrivacyGatedCaptureDevice;
use crate::core::graph::graph_snapshot::GraphOnlyNodesAsDrawn;
use crate::core::graph::{
    GraphNodeWithComponents, GraphState, ObservableGraphReadiness,
    NodeRunId, StateComponent, StepProgressOfOneNodeComponent, WhyTheNodeLeaves,
};
use crate::core::logging::polled_in_a_project_log_route_entry;
use crate::core::nodes::{NodeSpec, NodeState};
use crate::core::pubsub::RuntimeEvent;
use crate::core::runtime::projects_loaded_in_this_runtime::live_graph_reconciled_to_a_graph_document::{
    LiveLinkAsGiven, LiveNodeAsTheGraphHoldsIt, the_live_links_as_given_by_node_uuid_of,
    the_live_nodes_as_given_of,
};
use crate::core::runtime::runtime::EngineResourcesSharedByEveryProject;
use crate::core::runtime::projects_loaded_in_this_runtime::machine_state_directory::ProjectFailureKind;
use crate::core::runtime::projects_loaded_in_this_runtime::project_condition::ProjectStartRefusal;
use crate::core::runtime::projects_loaded_in_this_runtime::project_step_coordinator::ProjectStepCoordinatorOfOneProject;
use crate::core::runtime::{RuntimeOperations, RuntimeStatus};
use crate::core::runtime::operations_runtime::ALifecycleChange;
use crate::core::{Error, InputLinkPortRef, OutputLinkPortRef, Result};

impl LoadedProjectInThisRuntime {
    /// The clock this comp's graph names, started now and published on a board
    /// its helpers read.
    fn this_projects_clock_starting_now(
        &self,
        engine: &EngineResourcesSharedByEveryProject,
        project_clock_spec: ProjectClockSpec,
    ) -> Result<ProjectClock> {
        let project_clock = ProjectClock::starting_now(project_clock_spec);
        let board_service_name = format!(
            "streamlib/{}/project-clock/{}",
            self.project_id(),
            crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix()
        );
        let board = engine
            .iceoryx2_node
            .create_project_clock_board(&board_service_name, project_clock.published())?;
        Ok(project_clock.published_on(board))
    }

    /// The runtime context made at this project's start, `None` before it and
    /// after its stop.
    pub(crate) fn runtime_context_while_started(&self) -> Option<Arc<RuntimeContext>> {
        self.runtime_context.lock().clone()
    }

    /// Run this started project's scaled clock at `scale` from now on and
    /// publish it to the comp's helpers; its graph keeps the clock it
    /// declared, which the next start runs.
    ///
    /// Refused naming the project when it is not started, its clock is real or
    /// stepped, or `scale` is one this runtime does not run; and a scale above
    /// 1, which runs the clock in steps, naming a node that runs its own
    /// callbacks when the project holds one.
    pub fn set_project_clock_scale(&self, scale: f64) -> Result<ProjectClockReading> {
        let Some(this_projects_runtime_context) = self.runtime_context.lock().clone() else {
            return Err(Error::Runtime(format!(
                "the project `{}` is not started, so it has no clock running to scale",
                self.project_id()
            )));
        };
        // In the turn the tellings of the places on the beat take, so none that saw the clock
        // run one way lands once it runs the other.
        let rescaled = self
            .compiler
            .the_turn_of_each_telling_of_the_places_on_the_beat()
            .change_how_the_clock_runs(|| {
                this_projects_runtime_context
                    .project_clock
                    .rescale_unless_a_node_holds_it_under_real_time(
                        self.project_id(),
                        scale,
                        || self.a_node_that_paces_its_own_callbacks(),
                    )
            })?;
        tracing::info!(
            "the project `{}` runs its clock at {scale}× from now on",
            self.project_id()
        );
        Ok(rescaled)
    }

    /// The display name of a node in this project that runs its own callbacks
    /// inside the step barrier and has not stopped or failed, when one does.
    fn a_node_that_paces_its_own_callbacks(&self) -> Option<String> {
        self.compiler.scope_reading(|graph| {
            graph
                .traversal()
                .v(())
                .iter()
                .find(|node| {
                    node.get::<StepProgressOfOneNodeComponent>()
                        .is_some_and(|step_progress| step_progress.0.paces_its_own_callbacks())
                        && !node.get::<StateComponent>().is_some_and(|state| {
                            matches!(state.current(), NodeState::Stopped | NodeState::Error)
                        })
                })
                .map(|node| node.display_name.clone())
        })
    }

    // =========================================================================
    // Lifecycle
    // =========================================================================

    /// Start the project: the engine's GPU context — created now when no project
    /// has started — viewed through this project's surface store and pipeline
    /// cache, its own runtime context, then a commit of every queued change.
    ///
    /// A refused start answers what its failure is beside the refusal.
    #[tracing::instrument(name = "project.start", skip_all, fields(project = %self.project_id()))]
    pub fn start(self: &Arc<Self>) -> std::result::Result<(), ProjectStartRefusal> {
        let _entered_this_projects_log_route = self.log_route().enter_on_this_thread();
        let _no_graph_edits_open = self
            .hold_the_one_writer_for_a_lifecycle_change(ALifecycleChange::Start)
            .map_err(ProjectStartRefusal::as_a(
                ProjectFailureKind::GraphEditsHeldOpen,
            ))?;
        let _one_start_or_stop_at_a_time = self.one_start_or_stop_at_a_time.lock();
        if self.this_projects_shutdown_escalation().is_requested() {
            return Err(ProjectStartRefusal {
                kind: ProjectFailureKind::ProjectShuttingDown,
                refusal: Error::Runtime(format!(
                    "the project `{}` was not started: its shutdown has been requested, and a \
                     project that shut down is loaded again rather than restarted",
                    self.project_id()
                )),
            });
        }
        if let Some(why_it_cannot_run) = self.why_its_graph_as_held_keeps_this_comp_from_running() {
            return Err(ProjectStartRefusal {
                kind: why_it_cannot_run.kind,
                refusal: Error::Runtime(format!(
                    "the project `{}` was not started: {why_it_cannot_run}",
                    self.project_id()
                )),
            });
        }
        let project_clock_spec = self.compiler.scope(|graph, _tx| graph.project_clock_spec());
        crate::core::context::refuse_a_project_clock_this_runtime_cannot_run(
            &project_clock_spec,
            self.project_id(),
        )
        .map_err(ProjectStartRefusal::as_a(
            ProjectFailureKind::ProjectClockNotRunnable,
        ))?;
        crate::vulkan::rhi::device::device_loss::refuse_where_the_gpu_is_lost()
            .map_err(ProjectStartRefusal::as_a(ProjectFailureKind::GpuLost))?;
        *self.status.lock() = RuntimeStatus::Starting;
        self.is_held_from_its_document
            .store(false, Ordering::Release);
        tracing::info!("[start] Starting the project `{}`", self.project_id());
        self.publish_on_this_projects_topic(RuntimeEvent::RuntimeStarting);

        let engine = &self.engine_resources_shared_by_every_project;
        let gpu = engine
            .gpu_context_view_for_a_starting_project(|engine_gpu_context| {
                self.this_projects_view_of_the_engines_gpu_context(engine_gpu_context)
            })
            .map_err(|engine_refusal| ProjectStartRefusal {
                kind: ProjectFailureKind::GpuContextNotMade,
                refusal: Error::EngineResourceRefusedAtAProjectsStart(engine_refusal.to_string()),
            })?;

        let project_clock = Arc::new(
            self.this_projects_clock_starting_now(engine, project_clock_spec)
                .map_err(ProjectStartRefusal::as_a(
                    ProjectFailureKind::ProjectClockBoardNotMade,
                ))?,
        );
        self.this_projects_identity_and_handles
            .performance_recorder
            .tell_the_helpers_reading(&project_clock);
        self.compiler.scope(|graph, _tx| {
            graph
                .values_wires_carry_into_settings()
                .record_the_messages_with(Arc::clone(
                    &self.this_projects_identity_and_handles.performance_recorder,
                ));
        });
        let budget = gpu.graphics_frames_in_flight_budget();
        budget.follow_the_project_clock(Arc::clone(&project_clock));
        budget.let_each_node_have_in_flight(
            self.compiler
                .scope(|graph, _tx| graph.graphics_frames_in_flight()),
        );
        let audio_clock = platform_audio_clock_for_one_stream();

        // The context holds this project as its runtime operations; the cycle
        // is broken when `stop()` clears the context.
        let this_project_as_its_runtime_operations: Arc<dyn RuntimeOperations> =
            Arc::clone(self) as Arc<dyn RuntimeOperations>;
        let this_projects_runtime_context = Arc::new(RuntimeContext::new(
            gpu,
            project_clock,
            Arc::clone(&engine.runtime_id),
            this_project_as_its_runtime_operations,
            engine.tokio_runtime_variant.handle(),
            engine.iceoryx2_node.clone(),
            Arc::clone(&audio_clock),
            engine.runtime_directory.clone(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            engine.surface_share_service_path.clone(),
            #[cfg(target_os = "macos")]
            engine.surface_share_mach_service_rendezvous.clone(),
            Arc::clone(&engine.shared_native_services),
            Arc::clone(&self.this_projects_identity_and_handles),
        ));
        *self.runtime_context.lock() = Some(Arc::clone(&this_projects_runtime_context));
        self.hold_the_project_time_of_the_clock_it_starts_on_when_held(
            &this_projects_runtime_context.project_clock,
        );

        self.compiler.scope(|graph, _tx| {
            graph.set_state(GraphState::Running);
        });

        // Started before the commit so the commit compiles.
        *self.status.lock() = RuntimeStatus::Started;

        tracing::info!("[start] Committing pending graph operations");
        self.compiler
            .commit(&this_projects_runtime_context)
            .map_err(ProjectStartRefusal::as_a(
                ProjectFailureKind::GraphCompileFailed,
            ))?;
        self.start_the_hand_over_of_what_wires_into_settings_carry(&this_projects_runtime_context);
        self.start_measuring_its_live_performance(&this_projects_runtime_context);
        self.start_telling_of_its_node_reports_and_link_states(&this_projects_runtime_context);

        let earlier_step_coordinator = self.step_coordinator.lock().take();
        if let Some(earlier_step_coordinator) = earlier_step_coordinator {
            earlier_step_coordinator.stop();
        }
        *self.step_coordinator.lock() = Some(
            ProjectStepCoordinatorOfOneProject::start(
                Weak::clone(&self.this_project),
                self.project_id(),
                Arc::clone(&this_projects_runtime_context.project_clock),
                this_projects_runtime_context.gpu.clone(),
            )
            .map_err(ProjectStartRefusal::as_a(
                ProjectFailureKind::StepCoordinatorNotStarted,
            ))?,
        );

        tracing::info!("[start] The project `{}` started", self.project_id());
        self.publish_on_this_projects_topic(RuntimeEvent::RuntimeStarted);
        Ok(())
    }

    /// Start the task that hands each node what a Value wire into one of its settings carried,
    /// or what the setting reads once its wire is taken off, on `runtime_context`'s async
    /// runtime, in place of one an earlier start left.
    fn start_the_hand_over_of_what_wires_into_settings_carry(
        &self,
        runtime_context: &RuntimeContext,
    ) {
        let carried = self
            .compiler
            .scope(|graph, _tx| Arc::clone(graph.values_wires_carry_into_settings()));
        let this_project = Weak::clone(&self.this_project);
        let hand_over = runtime_context
            .tokio_handle()
            .spawn(polled_in_a_project_log_route_entry(
                Arc::clone(runtime_context.this_projects_log_route()),
                async move {
                    loop {
                        carried.a_node_waits_for_its_values().await;
                        let Some(project) = this_project.upgrade() else {
                            return;
                        };
                        project.hand_each_node_what_the_wires_into_its_settings_carried();
                    }
                },
            ));
        if let Some(earlier) = self
            .hand_over_of_what_wires_into_settings_carry
            .lock()
            .replace(hand_over)
        {
            earlier.abort();
        }
    }

    /// Hand each node a Value wire into one of its settings carried a new value into, or took
    /// a wire off, what its inputs read now, as a value set on them is handed, each node on its
    /// own: a function node read inside an island through each island evaluating it, so one
    /// that refuses, or whose island does, is logged, keeps what it read, and leaves every other
    /// node handed its values.
    fn hand_each_node_what_the_wires_into_its_settings_carried(&self) {
        let nodes: Vec<(NodeRunId, bool)> = self.compiler.scope_reading(|graph| {
            graph
                .values_wires_carry_into_settings()
                .take_each_node_waiting_for_its_values()
                .into_iter()
                .filter_map(|node| graph.node_by_uuid(node).map(|node| node.id.clone()))
                .map(|node_id| {
                    let read_inside_an_island =
                        runs_inside_the_read_of_each_node_it_feeds(graph, &node_id);
                    (node_id, read_inside_an_island)
                })
                .collect()
        });
        if nodes.is_empty() {
            return;
        }
        let graph_lock = self.compiler.graph_lock();
        self.with_no_other_input_value_change(|| {
            for (node_id, read_inside_an_island) in &nodes {
                let node_id = std::slice::from_ref(node_id);
                let handed_over = if *read_inside_an_island {
                    hand_each_reader_an_island_evaluating_the_nodes_again_when_it_changed(
                        &mut graph_lock.write(),
                        node_id,
                    )
                } else {
                    deliver_the_unlinked_input_values_of_each_node(graph_lock, node_id)
                };
                if let Err(not_handed_over) = handed_over {
                    tracing::warn!(
                        node = %node_id[0],
                        %not_handed_over,
                        "a node was not handed what a wire into one of its settings carried"
                    );
                }
            }
        });
    }

    /// This project's view of the engine's GPU context: its own surface store,
    /// owned as `<runtime id>/<project name>#<project tag>` and connected to the
    /// engine's one surface-sharing service, and its own pipeline-cache
    /// directory.
    fn this_projects_view_of_the_engines_gpu_context(
        &self,
        engine_gpu_context: &GpuContext,
    ) -> Result<GpuContext> {
        let pipeline_cache_directory = self
            .project_directory()
            .join(".tatolab")
            .join("cache")
            .join("pipeline-cache");

        let surface_store = Some(
            self.engine_resources_shared_by_every_project
                .a_connected_surface_store_owned_by(self.surface_owner_key())?,
        );

        Ok(engine_gpu_context.view_for_one_loaded_project(
            self.project_tag(),
            surface_store,
            &pipeline_cache_directory,
            Arc::clone(&self.this_projects_identity_and_handles.performance_recorder),
        ))
    }

    #[tracing::instrument(name = "project.stop", skip_all, fields(project = %self.project_id()))]
    pub fn stop(&self) -> Result<()> {
        let _no_graph_edits_open =
            self.hold_the_one_writer_for_a_lifecycle_change(ALifecycleChange::Stop)?;
        let _one_start_or_stop_at_a_time = self.one_start_or_stop_at_a_time.lock();
        self.stop_holding_the_start_or_stop_lock().0
    }

    /// [`Self::stop`] with the start-or-stop lock already held, answering beside its outcome
    /// the nodes and links the graph held as their removal was queued, in the one graph scope
    /// that queued it, so no edit lands between the two.
    fn stop_holding_the_start_or_stop_lock(
        &self,
    ) -> (
        Result<()>,
        Vec<LiveNodeAsTheGraphHoldsIt>,
        Vec<LiveLinkAsGiven>,
    ) {
        let _entered_this_projects_log_route = self.log_route().enter_on_this_thread();
        {
            let mut project_status = self.status.lock();
            if *project_status == RuntimeStatus::Stopped {
                tracing::debug!("[stop] Already stopped");
                return (Ok(()), Vec::new(), Vec::new());
            }
            *project_status = RuntimeStatus::Stopping;
        }

        tracing::info!("[stop] Stopping the project `{}`", self.project_id());
        self.publish_on_this_projects_topic(RuntimeEvent::RuntimeStopping);
        if let Some(hand_over) = self
            .hand_over_of_what_wires_into_settings_carry
            .lock()
            .take()
        {
            hand_over.abort();
        }
        *self.measuring_its_live_performance.lock() = None;
        *self.telling_of_its_node_reports_and_link_states.lock() = None;
        self.input_values_moving.end_every_move();

        let step_coordinator = self.step_coordinator.lock().take();
        if let Some(step_coordinator) = step_coordinator {
            self.teardown_progress_note()
                .note_what_the_teardown_is_waiting_on("the step coordinator");
            step_coordinator.stop();
        }

        let this_projects_runtime_context_while_started = self.runtime_context.lock().clone();
        let (node_count, nodes_torn_down, links_torn_down) = self.compiler.scope(|graph, tx| {
            let nodes_torn_down = the_live_nodes_as_given_of(graph);
            let links_torn_down = the_live_links_as_given_by_node_uuid_of(graph);
            let node_run_ids: Vec<NodeRunId> = graph.traversal().v(()).ids();
            let count = node_run_ids.len();
            for proc_id in node_run_ids {
                tx.log(PendingOperation::RemoveNode(
                    proc_id,
                    WhyTheNodeLeaves::TornDownWithItsProjectsRun,
                ));
            }
            graph.set_state(GraphState::Idle);
            (count, nodes_torn_down, links_torn_down)
        });
        tracing::info!("[stop] Queued removal of {} node(s)", node_count);

        let mut node_removal_outcome = Ok(());
        if let Some(this_projects_runtime_context) = this_projects_runtime_context_while_started {
            tracing::debug!("[stop] Committing node teardown");
            self.teardown_progress_note()
                .note_what_the_teardown_is_waiting_on("removing every node");
            node_removal_outcome = self.compiler.commit(&this_projects_runtime_context);
            if let Err(removal_failure) = &node_removal_outcome {
                tracing::error!("[stop] Removing the nodes failed: {removal_failure}");
            }
            *self.graph_only_nodes_as_drawn.lock() = GraphOnlyNodesAsDrawn::default();
            self.compiler.scope(|this_comps_graph, _tx| {
                this_comps_graph.set_node_names_the_graph_only_nodes_hold(HashSet::new());
                this_comps_graph.set_comps_the_project_places(HashSet::new());
            });

            self.teardown_progress_note()
                .note_what_the_teardown_is_waiting_on("the audio clock");
            if let Err(e) = this_projects_runtime_context.audio_clock().stop() {
                tracing::warn!("[stop] Failed to stop audio clock: {}", e);
            }

            // Every reader is gone with its node, and each release goes
            // through the surface store, so before it closes.
            self.teardown_progress_note()
                .note_what_the_teardown_is_waiting_on(
                    "releasing the frames its restarted nodes left to their readers",
                );
            this_projects_runtime_context
                .gpu
                .release_every_slot_outliving_its_producer();

            self.teardown_progress_note()
                .note_what_the_teardown_is_waiting_on("the project's surface store");
            this_projects_runtime_context.gpu.clear_surface_store();

            // After the store closes: its leases, like its helpers', are
            // released as the service sees the connection go.
            self.teardown_progress_note()
                .note_what_the_teardown_is_waiting_on("freeing the project's shared pool entries");
            this_projects_runtime_context
                .gpu
                .free_every_unheld_shared_pool_entry_the_project_last_acquired(self.project_tag());
        }
        self.release_every_surface_this_project_registered();

        *self.runtime_context.lock() = None;

        *self.status.lock() = RuntimeStatus::Stopped;
        self.publish_on_this_projects_topic(RuntimeEvent::RuntimeStopped);
        tracing::info!("[stop] The project `{}` stopped", self.project_id());
        (node_removal_outcome, nodes_torn_down, links_torn_down)
    }

    /// End this comp's run after its start was refused, holding it from its document until
    /// its next start: every node torn down and put back as the graph held it, each with the
    /// values set live on its inputs.
    #[tracing::instrument(name = "comp.end_its_run_holding_the_graph", skip_all, fields(project = %self.project_id()))]
    pub fn end_its_run_holding_the_graph(&self) -> Result<()> {
        let _no_graph_edits_open =
            self.hold_the_one_writer_for_a_lifecycle_change(ALifecycleChange::Stop)?;
        let _one_start_or_stop_at_a_time = self.one_start_or_stop_at_a_time.lock();
        self.with_no_other_input_value_change(|| self.end_the_run_and_put_the_graph_back())
    }

    /// [`Self::end_its_run_holding_the_graph`] with the start-or-stop lock held and no input
    /// value changing.
    fn end_the_run_and_put_the_graph_back(&self) -> Result<()> {
        if self.runtime_context.lock().is_none() {
            self.is_held_from_its_document
                .store(true, Ordering::Release);
            return Ok(());
        }
        let graph_only_nodes_as_drawn = self.graph_only_nodes_as_drawn.lock().clone();
        let (teardown_outcome, nodes_of_the_graph, links_of_the_graph) =
            self.stop_holding_the_start_or_stop_lock();

        // In one commit on this thread: the stop holds the project's one writer, so an edit
        // that waited for it would wait for itself.
        self.in_one_commit_on_this_thread(|| {
            let mut node_run_id_of_each_node_uuid: HashMap<Uuid, NodeRunId> =
                HashMap::with_capacity(nodes_of_the_graph.len());
            for node in nodes_of_the_graph {
                let spec = NodeSpec::of_the_type(node.node_type)
                    .with_display_name(node.display_name)
                    .with_input_values_and_studio_fields(node.input_values, node.studio)
                    .with_node_uuid(node.node_uuid);
                let put_back = self.add_node_of_a_validated_graph_load(spec)?;
                node_run_id_of_each_node_uuid.insert(node.node_uuid, put_back.node_run_id);
            }
            let node_of = |node_uuid: &Uuid| -> Result<NodeRunId> {
                node_run_id_of_each_node_uuid
                    .get(node_uuid)
                    .cloned()
                    .ok_or_else(|| {
                        Error::GraphError(format!("the held graph holds no node {node_uuid}"))
                    })
            };
            for LiveLinkAsGiven {
                link_as_given: link,
                ..
            } in links_of_the_graph
            {
                self.connect_while_no_input_value_changes(
                    OutputLinkPortRef::new(node_of(&link.source_node)?, &link.source_port)
                        .at_member(link.source_member.clone()),
                    InputLinkPortRef::new(node_of(&link.target_node)?, &link.target_port)
                        .at_member(link.target_member.clone()),
                )?;
            }
            Ok(())
        })?;
        let node_names_the_graph_only_nodes_hold = graph_only_nodes_as_drawn.node_names_cast();
        let comps_the_project_places = graph_only_nodes_as_drawn
            .fragments_as_drawn
            .the_comps_a_projects_root_places();
        self.compiler.scope(|this_comps_graph, _tx| {
            this_comps_graph
                .set_node_names_the_graph_only_nodes_hold(node_names_the_graph_only_nodes_hold);
            this_comps_graph.set_comps_the_project_places(comps_the_project_places);
        });
        *self.graph_only_nodes_as_drawn.lock() = graph_only_nodes_as_drawn;
        *self.status.lock() = RuntimeStatus::Initial;
        self.is_held_from_its_document
            .store(true, Ordering::Release);
        self.publish_on_this_projects_topic(RuntimeEvent::GraphDidChange);
        teardown_outcome
    }

    pub fn is_held_from_its_document(&self) -> bool {
        self.is_held_from_its_document.load(Ordering::Acquire)
    }

    /// Hold this comp, loaded and never started, from its document until its start.
    pub fn hold_from_its_document_without_a_start(&self) {
        self.is_held_from_its_document
            .store(true, Ordering::Release);
    }

    /// Hand this project `starting_it_again`, the task that starts it again by itself after its
    /// refused start, ending the one an earlier refusal handed it.
    pub(in crate::core::runtime) fn start_again_by(
        &self,
        starting_it_again: tokio::task::JoinHandle<()>,
    ) {
        *self.start_again_after_its_refusal.lock() = Some(EndedWhenLetGo(starting_it_again));
    }

    // =========================================================================
    // Graph readiness
    // =========================================================================

    pub fn observable_graph_readiness(&self) -> ObservableGraphReadiness {
        ObservableGraphReadiness::new(self.compiler.scope(|graph, _tx| {
            graph
                .traversal()
                .v(())
                .iter()
                .filter_map(|node| {
                    Some((node.id.clone(), node.get::<StateComponent>()?.clone_inner()))
                })
                .collect()
        }))
    }

    /// Each capture device a node of this project refused at `setup()` because
    /// nobody had asked the user for its access, once each, in order.
    pub fn capture_devices_whose_access_was_never_asked_for(
        &self,
    ) -> Vec<PrivacyGatedCaptureDevice> {
        let mut capture_devices: Vec<PrivacyGatedCaptureDevice> =
            self.compiler.scope(|graph, _tx| {
                graph
                    .traversal()
                    .v(())
                    .iter()
                    .filter_map(|node| {
                        node.get::<StateComponent>()?
                            .clone_inner()
                            .capture_device_access_never_asked_for()
                    })
                    .collect()
            });
        capture_devices.sort();
        capture_devices.dedup();
        capture_devices
    }

    pub fn wait_until_every_node_is_running(&self, timeout: Duration) -> Result<()> {
        self.observable_graph_readiness()
            .wait_until_every_node_is_running(timeout)
    }
}
