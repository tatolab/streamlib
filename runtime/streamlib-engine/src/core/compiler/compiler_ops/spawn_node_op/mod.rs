// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use parking_lot::RwLock;

#[cfg(any(target_os = "macos", target_os = "ios"))]
use crate::apple::thread_priority::apply_thread_priority;
#[cfg(target_os = "linux")]
use crate::linux::thread_priority::apply_thread_priority;
#[cfg(target_os = "windows")]
use crate::windows::thread_priority::apply_thread_priority;

use crate::core::compiler::NodeThreadKind;
use crate::core::compiler::compiler_ops::open_iceoryx2_service_op::{
    graphics_time_on_graph_node, insert_loss_counts_on_graph_node_once,
    node_timings_reported_in_this_process_on_graph_node, note_the_execution_on_graph_node,
};
use crate::core::compiler::compiler_ops::shader_node_island::the_names_of_the_shader_nodes_joined_on;
use crate::core::compiler::scheduling::{SchedulingStrategy, scheduling_strategy_for_node};

use crate::core::context::{GpuContext, IsolationTier, RuntimeContext, RuntimeContextFullAccess};
use crate::core::descriptors::{NodeClassImportPath, NodeRuntime};
use crate::core::error::{Error, Result};
use crate::core::execution::readable_wake_descriptor::OwnedWaitedDescriptor;
use crate::core::execution::thread_runner::full_access_grant_or_fail_the_node_as_untrusted;
use crate::core::execution::{ProcessExecution, run_node_loop};
use crate::core::graph::{
    Graph, GraphNodeWithComponents, NodeFailureCause, NodeInstanceWithItsOutOfProcessLinkWiring,
    NodeLossCounts, NodeReadyBarrierComponent, NodeRunId, ObservableNodeState,
    ShutdownChannelComponent, StateComponent, StepProgressOfOneNode,
    StepProgressOfOneNodeComponent, ThreadHandleComponent,
};
use crate::core::nodes::{NodeInstance, NodeState};
use crate::core::runtime::what_a_panic_said;

mod port_left_unsettled_refusal;
use port_left_unsettled_refusal::refuse_a_port_its_first_builds_left_awaiting_its_device_stream_format;

#[tracing::instrument(name = "compiler.spawn_node", skip(graph_arc, runtime_ctx), fields(node_run_id = node_run_id.as_ref()))]
pub(crate) fn spawn_node(
    graph_arc: Arc<RwLock<Graph>>,
    runtime_ctx: &Arc<RuntimeContext>,
    node_run_id: impl AsRef<str>,
) -> Result<()> {
    let node_run_id = node_run_id.as_ref();

    // Check if already has a thread or subprocess (already running)
    {
        let graph = graph_arc.read();
        let already_running = graph
            .traversal()
            .v(node_run_id)
            .first()
            .map(|n| n.has::<ThreadHandleComponent>())
            .unwrap_or(false);
        if already_running {
            return Ok(());
        }
    }

    let runtime = {
        let graph = graph_arc.read();
        let proc_type = graph
            .traversal()
            .v(node_run_id)
            .first()
            .map(|n| n.node_type().clone());
        proc_type
            .as_ref()
            .and_then(|ident| graph.node_types_this_project_resolves().descriptor(ident))
            .map(|d| d.runtime.clone())
            .unwrap_or(NodeRuntime::Rust)
    };

    // Extract barrier before spawning (needed for both paths)
    let (barrier_component, proc_id_clone) = {
        let mut graph = graph_arc.write();
        let node_mut = graph
            .traversal_mut()
            .v(node_run_id)
            .first_mut()
            .ok_or_else(|| Error::NodeNotFound(format!("Node '{}' not found", node_run_id)))?;

        let barrier = node_mut
            .remove::<NodeReadyBarrierComponent>()
            .ok_or_else(|| {
                Error::Runtime(format!(
                    "Node '{}' has no NodeReadyBarrierComponent",
                    node_run_id
                ))
            })?;

        (barrier, NodeRunId::from(node_run_id))
    };

    let strategy = {
        let graph = graph_arc.read();
        let node =
            graph.traversal().v(&proc_id_clone).first().ok_or_else(|| {
                Error::NodeNotFound(format!("Node '{}' not found", proc_id_clone))
            })?;
        scheduling_strategy_for_node(graph.node_types_this_project_resolves(), node)
    };

    let runtime_label = match runtime {
        NodeRuntime::Rust => "Rust node",
        NodeRuntime::Python => "Python node",
    };
    tracing::info!(
        "[{}] Spawning {} with strategy: {}",
        node_run_id,
        runtime_label,
        strategy.description()
    );

    match strategy {
        SchedulingStrategy::DedicatedThread { priority } => {
            spawn_dedicated_thread(
                graph_arc,
                runtime_ctx,
                proc_id_clone,
                priority,
                barrier_component,
                runtime,
            )?;
        }
    }

    Ok(())
}

/// Have both ends of the links of `node`, which `node_context` is of, record what becomes of their
/// messages while its project is recorded.
fn record_the_messages_of_the_node(node_context: &RuntimeContext, node: &NodeInstance) {
    if let Some(output_writer_inner) = node.iceoryx2_output_writer_inner() {
        node_context.record_the_messages_of_its_node_with(output_writer_inner.records_messages());
    }
    if let Some(input_mailboxes_inner) = node.iceoryx2_input_mailboxes_inner() {
        node_context.record_the_messages_of_its_node_with(input_mailboxes_inner.records_messages());
    }
}

fn spawn_dedicated_thread(
    graph_arc: Arc<RwLock<Graph>>,
    runtime_ctx: &Arc<RuntimeContext>,
    node_run_id: NodeRunId,
    priority: crate::core::execution::ThreadPriority,
    mut barrier: NodeReadyBarrierComponent,
    runtime: NodeRuntime,
) -> Result<()> {
    // Clone Arcs for thread
    let graph_arc_clone = Arc::clone(&graph_arc);
    let runtime_ctx_clone = Arc::clone(runtime_ctx);
    let proc_id_clone = node_run_id.clone();

    let ANodeBuiltForItsThread {
        node_to_attach,
        node_type,
        execution_the_node_runs_in,
        step_progress,
    } = build_the_node_declaring_how_it_runs(&graph_arc.read(), &node_run_id)?;

    if let Some(output_writer_inner) = node_to_attach
        .node_instance
        .lock()
        .iceoryx2_output_writer_inner()
    {
        output_writer_inner.reach_the_project_clock(Arc::clone(&runtime_ctx.project_clock));
    }
    if let Some(input_mailboxes_inner) = node_to_attach
        .node_instance
        .lock()
        .iceoryx2_input_mailboxes_inner()
    {
        input_mailboxes_inner.reach_the_project_clock(Arc::clone(&runtime_ctx.project_clock));
        input_mailboxes_inner.reach_the_claim_of_the_pooled_gpu_frames_its_bundles_hold(
            runtime_ctx
                .gpu
                .claim_of_a_pooled_gpu_frame_against_producer_reuse(),
        );
    }
    let node_arc_clone = Arc::clone(&node_to_attach.node_instance);
    let thread_kind = match runtime {
        NodeRuntime::Rust => NodeThreadKind::NativeNode,
        NodeRuntime::Python => NodeThreadKind::HelperProcessHost,
    };

    let isolation_tier = IsolationTier::TrustedInstalled;

    let its_step_progress_if_its_thread_never_starts = Arc::clone(&step_progress);
    let thread = start_the_nodes_thread(
        std::thread::Builder::new().stack_size(8 * 1024 * 1024),
        &its_step_progress_if_its_thread_never_starts,
        move || {
            let _entered_the_projects_log_route = runtime_ctx_clone
                .this_projects_log_route()
                .enter_on_this_thread();
            let current_thread = std::thread::current();
            let thread_id = current_thread.id();
            crate::core::runtime::mark_this_thread_as_a_node_execution_thread();

            tracing::info!("[{}] Thread started: id={:?}", proc_id_clone, thread_id);

            // Skip the thread priority for Manual mode - real work runs on OS-managed callback threads
            let is_manual = node_arc_clone
                .lock()
                .execution_config()
                .execution
                .is_manual();
            if is_manual {
                tracing::info!(
                    "[{}] Manual mode: skipping thread priority (callbacks use OS threads)",
                    proc_id_clone
                );
            } else if let Err(e) = apply_thread_priority(priority) {
                tracing::warn!(
                    "[{}] Failed to apply {:?} thread priority: {}",
                    proc_id_clone,
                    priority,
                    e
                );
            }

            // === PHASE 1: Attach instance to graph ===
            tracing::trace!(
                "[{}] Attaching NodeInstanceComponent to graph",
                proc_id_clone
            );
            let (out_of_process_link_wiring, exec_config) = {
                let node = node_arc_clone.lock();
                (node.out_of_process_link_wiring(), node.execution_config())
            };
            let (node_timings_reported_in_this_process, graphics_time) = {
                let mut graph = graph_arc_clone.write();
                let node_timings_reported_in_this_process = match out_of_process_link_wiring {
                    Some(out_of_process_link_wiring) => {
                        insert_loss_counts_on_graph_node_once(
                            &mut graph,
                            &proc_id_clone,
                            NodeLossCounts::CountedInItsHelperProcess(
                                out_of_process_link_wiring.helper_placed_node_loss_counts(),
                            ),
                        );
                        None
                    }
                    None => node_timings_reported_in_this_process_on_graph_node(
                        &mut graph,
                        &proc_id_clone,
                    ),
                };
                if let Some(node) = graph.traversal_mut().v(&proc_id_clone).first_mut() {
                    node_to_attach.attach_to(node);
                }
                note_the_execution_on_graph_node(
                    &mut graph,
                    &proc_id_clone,
                    execution_the_node_runs_in.clone(),
                );
                (
                    node_timings_reported_in_this_process,
                    graphics_time_on_graph_node(&mut graph, &proc_id_clone).unwrap_or_default(),
                )
            };
            tracing::trace!("[{}] NodeInstanceComponent attached", proc_id_clone);

            // === PHASE 2: Signal ready, wait for wiring ===
            if !signal_ready_and_wait_for_continue(&mut barrier, &step_progress, &proc_id_clone) {
                return;
            }

            // === PHASE 3: Extract components for setup and loop ===
            let (
                state_arc,
                shutdown_rx,
                shutdown_wake_fd,
                node_display_name,
                node_uuid,
                shader_nodes_joined_on_it,
            ) = {
                let mut graph = graph_arc_clone.write();
                let shader_nodes_joined_on_it =
                    the_names_of_the_shader_nodes_joined_on(&graph, &proc_id_clone);
                let node = match graph.traversal_mut().v(&proc_id_clone).first_mut() {
                    Some(n) => n,
                    None => {
                        tracing::error!("[{}] Node not found after wiring", proc_id_clone);
                        step_progress.note_it_never_runs();
                        return;
                    }
                };
                let node_display_name = node.display_name.clone();
                let node_uuid = node.node_uuid;

                let state = match node.get::<StateComponent>() {
                    Some(s) => s.clone_inner(),
                    None => {
                        tracing::error!("[{}] No StateComponent", proc_id_clone);
                        step_progress.note_it_never_runs();
                        return;
                    }
                };

                let (shutdown_rx, shutdown_wake_fd) =
                    match node.get_mut::<ShutdownChannelComponent>() {
                        Some(channel) => {
                            let rx = match channel.take_receiver() {
                                Some(rx) => rx,
                                None => {
                                    tracing::error!(
                                        "[{}] Shutdown receiver already taken",
                                        proc_id_clone
                                    );
                                    step_progress.note_it_never_runs();
                                    return;
                                }
                            };
                            let shutdown_wake_fd = clone_shutdown_wake_fd(channel, &proc_id_clone);
                            (rx, shutdown_wake_fd)
                        }
                        None => {
                            tracing::error!("[{}] No ShutdownChannelComponent", proc_id_clone);
                            step_progress.note_it_never_runs();
                            return;
                        }
                    };

                (
                    state,
                    shutdown_rx,
                    shutdown_wake_fd,
                    node_display_name,
                    node_uuid,
                    shader_nodes_joined_on_it,
                )
            }; // Lock released here

            let its_state_failed_on_a_panic = Arc::clone(&state_arc);
            let its_id_named_on_a_panic = proc_id_clone.clone();
            fail_the_node_as_panicked_when_its_thread_panics(
                &its_id_named_on_a_panic,
                &its_state_failed_on_a_panic,
                move || {
                    if execution_the_node_runs_in == ProcessExecution::Manual
                        && !step_progress.stands_outside_the_step_barrier()
                    {
                        let admitted =
                            runtime_ctx_clone.project_clock.admit_unless_it_steps(|| {
                                step_progress.note_it_paces_its_own_callbacks()
                            });
                        if !admitted {
                            let refusal = format!(
                                "the node `{node_display_name}` paces itself (execution = manual), \
                             so it cannot run in a project whose clock steps (stepped, or scaled \
                             above 1×), whose steps every node runs on"
                            );
                            tracing::error!("[{}] {refusal}", proc_id_clone);
                            state_arc
                                .fail_as(NodeFailureCause::PacesItselfInASteppedClock, refusal);
                            return;
                        }
                    }

                    let node_context = runtime_ctx_clone
                        .with_node_run_id(proc_id_clone.clone())
                        .with_node_display_name(node_display_name)
                        .with_node_uuid(node_uuid)
                        .with_node_state(Arc::clone(&state_arc))
                        .with_node_timings_reported_in_this_process(
                            node_timings_reported_in_this_process.clone(),
                        )
                        .with_the_graphics_time_of_its_node(Arc::clone(&graphics_time))
                        .with_a_row_for_its_node_in_recordings(shader_nodes_joined_on_it);
                    record_the_messages_of_the_node(&node_context, &node_arc_clone.lock());
                    node_context.show_what_this_thread_does_on_its_node();
                    let input_mailboxes = {
                        let tokio_handle = runtime_ctx_clone.tokio_handle();
                        let Some(full_access_grant) =
                            full_access_grant_or_fail_the_node_as_untrusted(
                                isolation_tier,
                                &state_arc,
                                &proc_id_clone,
                                "setup()",
                            )
                        else {
                            return;
                        };
                        let full_ctx =
                            RuntimeContextFullAccess::new(&node_context, full_access_grant);
                        let mut guard = node_arc_clone.lock();

                        tracing::info!(
                            "[{}] Calling setup (thread id={:?}, runtime={:?})",
                            proc_id_clone,
                            thread_id,
                            runtime,
                        );
                        let setup_result = run_setup_phase(runtime, &runtime_ctx_clone.gpu, || {
                            let _ = &tokio_handle;
                            guard.setup(&full_ctx)
                        });
                        if let Err(e) = setup_result {
                            tracing::error!("[{}] Setup failed: {}", proc_id_clone, e);
                            state_arc.fail_with_the_setup_refusal(&e);
                            return;
                        }
                        tracing::info!("[{}] Setup completed successfully", proc_id_clone);
                        guard.iceoryx2_input_mailboxes_inner()
                    };

                    // Held for as long as the node's thread runs, which ends the watch.
                    let _refusal_once_a_failed_first_build_lands =
                        match refuse_a_port_its_first_builds_left_awaiting_its_device_stream_format(
                            input_mailboxes,
                            &state_arc,
                            &shutdown_rx,
                            &node_type,
                            &proc_id_clone,
                        ) {
                            Ok(watch) => watch,
                            Err(words) => {
                                tracing::error!("[{}] {}", proc_id_clone, words);
                                state_arc.fail_as(
                                    NodeFailureCause::DeviceStreamFormatNeverSettled,
                                    words,
                                );
                                return;
                            }
                        };

                    // A node shut down while it set up or waited is stopping, not running; its
                    // loop takes the shutdown and tears it down.
                    if shutdown_rx.is_empty() {
                        state_arc.transition_to(NodeState::Running);
                    }

                    // === PHASE 5: Process loop ===
                    tracing::trace!(
                        "[{}] Entering process loop (thread id={:?})",
                        proc_id_clone,
                        thread_id
                    );
                    run_node_loop(
                        proc_id_clone,
                        node_arc_clone,
                        shutdown_rx,
                        shutdown_wake_fd,
                        state_arc,
                        step_progress,
                        exec_config,
                        node_context,
                        isolation_tier,
                    );
                },
            );
        },
    )?;

    // Attach thread handle
    {
        let mut graph = graph_arc.write();
        let node = graph
            .traversal_mut()
            .v(&node_run_id)
            .first_mut()
            .ok_or_else(|| Error::NodeNotFound(format!("Node '{}' not found", node_run_id)))?;
        node.insert(ThreadHandleComponent {
            join_handle: thread,
            kind: thread_kind,
        });
    }

    Ok(())
}

/// Start the node's thread with `builder`, running `the_nodes_thread`. A node whose thread
/// cannot start never runs, so it is noted so on `step_progress`, which declared how it runs
/// before the thread was asked for, and holds no step.
fn start_the_nodes_thread(
    builder: std::thread::Builder,
    step_progress: &StepProgressOfOneNode,
    the_nodes_thread: impl FnOnce() + Send + 'static,
) -> Result<std::thread::JoinHandle<()>> {
    builder.spawn(the_nodes_thread).map_err(|spawn_failure| {
        step_progress.note_it_never_runs();
        Error::Runtime(format!("Failed to spawn thread: {spawn_failure}"))
    })
}

/// A node of the graph built, with how it runs declared, for its thread to run.
pub(crate) struct ANodeBuiltForItsThread {
    pub(crate) node_to_attach: NodeInstanceWithItsOutOfProcessLinkWiring,
    pub(crate) node_type: NodeClassImportPath,
    /// How it runs: as its far side does, for a node run in a helper process.
    pub(crate) execution_the_node_runs_in: ProcessExecution,
    /// Its step progress, on its graph node, or a detached one for a node the
    /// graph holds none for.
    pub(crate) step_progress: Arc<StepProgressOfOneNode>,
}

/// Build the node `node_run_id` of `graph` and declare on its step progress
/// how it runs, as its instance says, before any thread of it starts: so every
/// telling of the nodes their places on the beat reads that off the graph.
pub(crate) fn build_the_node_declaring_how_it_runs(
    graph: &Graph,
    node_run_id: &NodeRunId,
) -> Result<ANodeBuiltForItsThread> {
    let node = graph
        .traversal()
        .v(node_run_id)
        .first()
        .ok_or_else(|| Error::NodeNotFound(format!("Node '{}' not found", node_run_id)))?;
    let node_to_attach = NodeInstanceWithItsOutOfProcessLinkWiring::from(
        graph.node_types_this_project_resolves().create(node)?,
    );
    let (paced_by_real_time, execution_the_node_runs_in) = {
        let instance = node_to_attach.node_instance.lock();
        let execution = instance
            .out_of_process_link_wiring()
            .map_or(instance.execution_config().execution, |wiring| {
                wiring.far_side_process_execution()
            });
        (instance.is_paced_by_real_time(), execution)
    };
    let step_progress = node
        .get::<StepProgressOfOneNodeComponent>()
        .map(|step_progress| Arc::clone(&step_progress.0))
        .unwrap_or_default();
    declare_how_the_node_runs(
        &step_progress,
        paced_by_real_time,
        &execution_the_node_runs_in,
    );
    Ok(ANodeBuiltForItsThread {
        node_to_attach,
        node_type: node.node_type().clone(),
        execution_the_node_runs_in,
        step_progress,
    })
}

/// Declare on `step_progress` how its node runs: outside the step barrier when
/// it is `paced_by_real_time`, finishing every step when it is continuous
/// inside it, and on the project's beat as `execution` says.
fn declare_how_the_node_runs(
    step_progress: &StepProgressOfOneNode,
    paced_by_real_time: bool,
    execution: &ProcessExecution,
) {
    if paced_by_real_time {
        step_progress.note_it_stands_outside_the_step_barrier();
    }
    if matches!(execution, ProcessExecution::Continuous { .. })
        && !step_progress.stands_outside_the_step_barrier()
    {
        step_progress.note_it_finishes_every_step();
    }
    step_progress.note_how_it_runs(execution);
}

/// Signal the compile that spawned the node that it is ready, then wait for the compile's
/// CONTINUE: whether it came. A node whose compile was abandoned before its wiring completed
/// never sets up, so it is noted on `step_progress` as never running.
fn signal_ready_and_wait_for_continue(
    barrier: &mut NodeReadyBarrierComponent,
    step_progress: &StepProgressOfOneNode,
    node_run_id: &NodeRunId,
) -> bool {
    tracing::trace!("[{node_run_id}] Signaling READY to compiler (instance attached)");
    barrier.signal_ready();
    tracing::trace!("[{node_run_id}] Waiting for CONTINUE signal (wiring in progress)...");
    if !barrier.wait_for_continue() {
        tracing::info!(
            "[{node_run_id}] Its compile failed before its wiring completed; the node never sets up"
        );
        step_progress.note_it_never_runs();
        return false;
    }
    tracing::trace!("[{node_run_id}] Received CONTINUE signal (wiring complete)");
    true
}

/// Run `the_nodes_thread`, the node's setup and loop, and fail the node for good as panicked
/// when it panics, so a node whose thread ended in a panic never reads as running.
fn fail_the_node_as_panicked_when_its_thread_panics(
    node_run_id: &NodeRunId,
    state: &ObservableNodeState,
    the_nodes_thread: impl FnOnce(),
) {
    let Err(panic_payload) =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(the_nodes_thread))
    else {
        return;
    };
    let what_it_said = what_a_panic_said(panic_payload.as_ref());
    tracing::error!("[{node_run_id}] the node's thread panicked: {what_it_said}");
    state.fail_as(
        NodeFailureCause::Panicked,
        format!("its thread panicked: {what_it_said}"),
    );
}

fn run_setup_phase<F>(runtime: NodeRuntime, gpu: &GpuContext, setup_body: F) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    let _ = gpu;
    match runtime {
        NodeRuntime::Rust | NodeRuntime::Python => setup_body(),
    }
}

fn clone_shutdown_wake_fd(
    channel: &ShutdownChannelComponent,
    proc_id: &NodeRunId,
) -> Option<OwnedWaitedDescriptor> {
    match channel.try_clone_shutdown_wake_fd() {
        Ok(fd) => Some(fd),
        Err(e) => {
            tracing::warn!(
                "[{}] Failed to clone the shutdown wake descriptor, reactive runner will \
                 fall back to channel-only shutdown: {}",
                proc_id,
                e
            );
            None
        }
    }
}

#[cfg(test)]
mod tests;
