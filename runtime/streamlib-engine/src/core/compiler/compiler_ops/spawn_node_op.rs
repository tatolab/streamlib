// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

#[cfg(unix)]
use std::os::fd::OwnedFd;

use parking_lot::RwLock;

use crate::core::compiler::NodeThreadKind;
use crate::core::compiler::compiler_ops::open_iceoryx2_service_op::insert_loss_counts_on_graph_node_once;
use crate::core::compiler::scheduling::{SchedulingStrategy, scheduling_strategy_for_node};

use crate::core::context::{GpuContext, IsolationTier, RuntimeContext, RuntimeContextFullAccess};
use crate::core::descriptors::NodeRuntime;
use crate::core::error::{Error, Result};
use crate::core::execution::thread_runner::full_access_grant_or_fail_the_node_as_untrusted;
use crate::core::execution::{ProcessExecution, run_node_loop};
use crate::core::graph::{
    FirstBuildsOfItsComputedValues, Graph, GraphNodeWithComponents, NodeFailureCause,
    NodeInstanceWithItsOutOfProcessLinkWiring, NodeLossCounts, NodeReadyBarrierComponent,
    NodeRunId, ObservableNodeState, ShutdownChannelComponent, StateComponent,
    StepProgressOfOneNodeComponent, ThreadHandleComponent,
};
use crate::core::nodes::NodeState;
use crate::core::runtime::what_a_panic_said;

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
            .and_then(|ident| graph.node_types_this_stream_resolves().descriptor(ident))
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
        scheduling_strategy_for_node(graph.node_types_this_stream_resolves(), node)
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

    let (node_to_attach, node_type) = {
        let graph = graph_arc.read();
        let node = graph
            .traversal()
            .v(&node_run_id)
            .first()
            .ok_or_else(|| Error::NodeNotFound(format!("Node '{}' not found", node_run_id)))?;
        let node_type = node.node_type().clone();
        (
            NodeInstanceWithItsOutOfProcessLinkWiring::from(
                graph.node_types_this_stream_resolves().create(node)?,
            ),
            node_type,
        )
    };

    if let Some(output_writer_inner) = node_to_attach
        .node_instance
        .lock()
        .iceoryx2_output_writer_inner()
    {
        output_writer_inner.reach_the_stream_clock(Arc::clone(&runtime_ctx.stream_clock));
    }
    if let Some(input_mailboxes_inner) = node_to_attach
        .node_instance
        .lock()
        .iceoryx2_input_mailboxes_inner()
    {
        input_mailboxes_inner.reach_the_stream_clock(Arc::clone(&runtime_ctx.stream_clock));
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

    let thread = std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let _entered_the_streams_log_route = runtime_ctx_clone
                .this_streams_log_route()
                .enter_on_this_thread();
            let current_thread = std::thread::current();
            let thread_id = current_thread.id();
            crate::core::runtime::mark_this_thread_as_a_node_execution_thread();

            tracing::info!("[{}] Thread started: id={:?}", proc_id_clone, thread_id);

            // Apply thread priority (platform-specific)
            // Skip for Manual mode - real work runs on OS-managed callback threads
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            {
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
                } else if let Err(e) =
                    crate::apple::thread_priority::apply_thread_priority(priority)
                {
                    tracing::warn!(
                        "[{}] Failed to apply {:?} thread priority: {}",
                        proc_id_clone,
                        priority,
                        e
                    );
                }
            }

            #[cfg(target_os = "linux")]
            {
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
                } else if let Err(e) =
                    crate::linux::thread_priority::apply_thread_priority(priority)
                {
                    tracing::warn!(
                        "[{}] Failed to apply {:?} thread priority: {}",
                        proc_id_clone,
                        priority,
                        e
                    );
                }
            }

            // === PHASE 1: Attach instance to graph ===
            tracing::trace!(
                "[{}] Attaching NodeInstanceComponent to graph",
                proc_id_clone
            );
            let (paced_by_real_time, out_of_process_link_wiring) = {
                let node = node_arc_clone.lock();
                (
                    node.is_paced_by_real_time(),
                    node.out_of_process_link_wiring(),
                )
            };
            {
                let mut graph = graph_arc_clone.write();
                if let Some(out_of_process_link_wiring) = out_of_process_link_wiring {
                    insert_loss_counts_on_graph_node_once(
                        &mut graph,
                        &proc_id_clone,
                        NodeLossCounts::CountedInItsHelperProcess(
                            out_of_process_link_wiring.helper_placed_node_loss_counts(),
                        ),
                    );
                }
                if let Some(node) = graph.traversal_mut().v(&proc_id_clone).first_mut() {
                    if paced_by_real_time
                        && let Some(step_progress) = node.get::<StepProgressOfOneNodeComponent>()
                    {
                        step_progress.0.note_it_stands_outside_the_step_barrier();
                    }
                    node_to_attach.attach_to(node);
                }
            }
            tracing::trace!("[{}] NodeInstanceComponent attached", proc_id_clone);

            // === PHASE 2: Signal ready, wait for wiring ===
            tracing::trace!(
                "[{}] Signaling READY to compiler (instance attached)",
                proc_id_clone
            );
            barrier.signal_ready();
            tracing::trace!(
                "[{}] Waiting for CONTINUE signal (wiring in progress)...",
                proc_id_clone
            );
            if !barrier.wait_for_continue() {
                tracing::info!(
                    "[{}] Its compile failed before its wiring completed; the node never sets up",
                    proc_id_clone
                );
                return;
            }
            tracing::trace!(
                "[{}] Received CONTINUE signal (wiring complete)",
                proc_id_clone
            );

            // === PHASE 3: Extract components for setup and loop ===
            let (
                state_arc,
                shutdown_rx,
                shutdown_wake_fd,
                step_progress,
                exec_config,
                execution_the_node_runs_in,
                node_display_name,
                node_uuid,
            ) = {
                let mut graph = graph_arc_clone.write();
                let node = match graph.traversal_mut().v(&proc_id_clone).first_mut() {
                    Some(n) => n,
                    None => {
                        tracing::error!("[{}] Node not found after wiring", proc_id_clone);
                        return;
                    }
                };
                let node_display_name = node.display_name.clone();
                let node_uuid = node.node_uuid;

                let state = match node.get::<StateComponent>() {
                    Some(s) => s.clone_inner(),
                    None => {
                        tracing::error!("[{}] No StateComponent", proc_id_clone);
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
                                    return;
                                }
                            };
                            let shutdown_wake_fd = clone_shutdown_wake_fd(channel, &proc_id_clone);
                            (rx, shutdown_wake_fd)
                        }
                        None => {
                            tracing::error!("[{}] No ShutdownChannelComponent", proc_id_clone);
                            return;
                        }
                    };

                let step_progress = node
                    .get::<StepProgressOfOneNodeComponent>()
                    .map(|step_progress| Arc::clone(&step_progress.0))
                    .unwrap_or_default();

                let (exec_config, execution_the_node_runs_in) = {
                    let node = node_arc_clone.lock();
                    let exec_config = node.execution_config();
                    let execution_the_node_runs_in = node.out_of_process_link_wiring().map_or(
                        exec_config.execution,
                        |out_of_process_link_wiring| {
                            out_of_process_link_wiring.far_side_process_execution()
                        },
                    );
                    (exec_config, execution_the_node_runs_in)
                };

                (
                    state,
                    shutdown_rx,
                    shutdown_wake_fd,
                    step_progress,
                    exec_config,
                    execution_the_node_runs_in,
                    node_display_name,
                    node_uuid,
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
                        let admitted = runtime_ctx_clone.stream_clock.admit_unless_it_steps(|| {
                            step_progress.note_it_paces_its_own_callbacks()
                        });
                        if !admitted {
                            let refusal = format!(
                                "the node `{node_display_name}` paces itself (execution = manual), \
                             so it cannot run in a stream whose clock steps (stepped, or scaled \
                             above 1×), whose steps every node runs on"
                            );
                            tracing::error!("[{}] {refusal}", proc_id_clone);
                            state_arc
                                .fail_as(NodeFailureCause::PacesItselfInASteppedClock, refusal);
                            return;
                        }
                    }

                    if matches!(
                        execution_the_node_runs_in,
                        ProcessExecution::Continuous { .. }
                    ) && !step_progress.stands_outside_the_step_barrier()
                    {
                        step_progress.note_it_finishes_every_step();
                    }

                    let node_context = runtime_ctx_clone
                        .with_node_run_id(proc_id_clone.clone())
                        .with_node_display_name(node_display_name)
                        .with_node_uuid(node_uuid)
                        .with_node_state(Arc::clone(&state_arc));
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
                            Err(e) => {
                                let words = the_words_of_a_port_left_unsettled(&e);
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
        })
        .map_err(|e| Error::Runtime(format!("Failed to spawn thread: {}", e)))?;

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

/// How long the wait for a node's first builds sleeps between two looks at them.
const A_LOOK_AT_THE_FIRST_BUILDS_EVERY: std::time::Duration = std::time::Duration::from_millis(2);

/// How long the watch on a node one of whose first builds failed sleeps between two looks at its
/// builds; it may watch for as long as the node runs, so it looks less often than the wait at
/// setup.
const A_LOOK_AFTER_A_FAILED_FIRST_BUILD_EVERY: std::time::Duration =
    std::time::Duration::from_millis(10);

/// Refuse the first port of `input_mailboxes` still awaiting the format of its node's device
/// stream once every computed value of the node has its first value, since the build that opens
/// the device a node's inputs name settles the port as it opens it. A node with no such port after
/// its body ran waits for nothing. Not refused now: a node shut down while it waits, and a node
/// one of whose first builds failed for good, whose device may be what failed it and which shows
/// that failure; that one is watched instead, and refused once the build lands, after an input
/// changes, without settling the port.
fn refuse_a_port_its_first_builds_left_awaiting_its_device_stream_format(
    input_mailboxes: Option<Arc<crate::iceoryx2::InputMailboxesInner>>,
    state: &Arc<ObservableNodeState>,
    shutdown_rx: &crossbeam_channel::Receiver<()>,
    node_type: &streamlib_node_schema::NodeClassImportPath,
    node_run_id: &NodeRunId,
) -> Result<Option<RefusalOnceAFailedFirstBuildLands>> {
    let Some(input_mailboxes) = input_mailboxes else {
        return Ok(None);
    };
    if the_first_port_still_awaiting_its_device_stream_format(&input_mailboxes).is_none() {
        return Ok(None);
    }
    // Looked at, never taken: the node's loop takes the shutdown and tears the node down.
    let shut_down = || !shutdown_rx.is_empty();
    loop {
        if shut_down() {
            return Ok(None);
        }
        match state.first_builds_of_its_computed_values() {
            FirstBuildsOfItsComputedValues::EveryOneLanded => break,
            FirstBuildsOfItsComputedValues::OneFailed => {
                return Ok(RefusalOnceAFailedFirstBuildLands::watch(
                    input_mailboxes,
                    Arc::clone(state),
                    node_type.clone(),
                    node_run_id,
                ));
            }
            FirstBuildsOfItsComputedValues::StillBuilding => {}
        }
        std::thread::sleep(A_LOOK_AT_THE_FIRST_BUILDS_EVERY);
    }
    if shut_down() {
        return Ok(None);
    }
    match the_first_port_still_awaiting_its_device_stream_format(&input_mailboxes) {
        Some(port) => Err(crate::iceoryx2::refuse_an_unsettled_match_device_sentinel(
            node_type, &port,
        )),
        None => Ok(None),
    }
}

fn the_first_port_still_awaiting_its_device_stream_format(
    input_mailboxes: &crate::iceoryx2::InputMailboxesInner,
) -> Option<String> {
    input_mailboxes
        .input_ports_still_awaiting_their_device_stream_format()
        .into_iter()
        .min()
}

/// The runtime's words for a node failed for `refusal`, a port left awaiting its device stream's
/// format once every computed value of the node had its first value.
fn the_words_of_a_port_left_unsettled(refusal: &Error) -> String {
    format!("a port left unsettled once every computed value had its first value: {refusal}")
}

/// The watch on a running node one of whose first builds failed for good and which holds a port
/// awaiting its device stream's format: once every computed value has its first value, it fails
/// the node as `device_stream_format_never_settled` while the port still awaits, and ends when it
/// settled. Dropped as the node's thread ends, which ends the watch and waits it out, so it never
/// outlives the run it watches.
struct RefusalOnceAFailedFirstBuildLands {
    run_ended: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl RefusalOnceAFailedFirstBuildLands {
    /// Watch the node `node_run_id`, whose state is `state`, of type `node_type`, holding
    /// `input_mailboxes`; none when its thread does not start, which leaves the node showing the
    /// failed build.
    fn watch(
        input_mailboxes: Arc<crate::iceoryx2::InputMailboxesInner>,
        state: Arc<ObservableNodeState>,
        node_type: streamlib_node_schema::NodeClassImportPath,
        node_run_id: &NodeRunId,
    ) -> Option<Self> {
        let run_ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watched_until = Arc::clone(&run_ended);
        let watched = node_run_id.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("{node_run_id}-unsettled-port-watch"))
            .spawn(move || {
                refuse_the_port_once_every_computed_value_has_its_first_value(
                    &input_mailboxes,
                    &state,
                    &node_type,
                    &watched,
                    &watched_until,
                )
            });
        match spawned {
            Ok(thread) => Some(Self {
                run_ended,
                thread: Some(thread),
            }),
            Err(why) => {
                tracing::error!(
                    "[{node_run_id}] the watch on a port its failed first build left unsettled \
                     did not start: {why}"
                );
                None
            }
        }
    }
}

impl Drop for RefusalOnceAFailedFirstBuildLands {
    fn drop(&mut self) {
        self.run_ended
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

/// Until `run_ended`, look at the builds of the node whose state is `state` and, once every
/// computed value has its first value, fail it while it runs as
/// `device_stream_format_never_settled` when a port of `input_mailboxes` still awaits its device
/// stream's format, or end the watch when none does.
fn refuse_the_port_once_every_computed_value_has_its_first_value(
    input_mailboxes: &crate::iceoryx2::InputMailboxesInner,
    state: &ObservableNodeState,
    node_type: &streamlib_node_schema::NodeClassImportPath,
    node_run_id: &NodeRunId,
    run_ended: &std::sync::atomic::AtomicBool,
) {
    while !run_ended.load(std::sync::atomic::Ordering::SeqCst) {
        if state.first_builds_of_its_computed_values()
            == FirstBuildsOfItsComputedValues::EveryOneLanded
        {
            let Some(port) =
                the_first_port_still_awaiting_its_device_stream_format(input_mailboxes)
            else {
                return;
            };
            let words = the_words_of_a_port_left_unsettled(
                &crate::iceoryx2::refuse_an_unsettled_match_device_sentinel(node_type, &port),
            );
            // A node not running yet is looked at again once it is.
            if state.fail_as_while_running(NodeFailureCause::DeviceStreamFormatNeverSettled, &words)
            {
                tracing::error!("[{node_run_id}] {words}");
                return;
            }
        }
        std::thread::park_timeout(A_LOOK_AFTER_A_FAILED_FIRST_BUILD_EVERY);
    }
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

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn clone_shutdown_wake_fd(
    channel: &ShutdownChannelComponent,
    proc_id: &NodeRunId,
) -> Option<OwnedFd> {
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

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn clone_shutdown_wake_fd(
    _channel: &ShutdownChannelComponent,
    _proc_id: &NodeRunId,
) -> Option<OwnedFd> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};
    use crate::core::nodes::NodeInstance;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;
    use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

    #[test]
    fn a_node_whose_first_builds_settled_no_match_device_contract_is_refused_naming_the_port() {
        let node = a_device_matched_audio_consumer_whose_port_is(|mailboxes| {
            mailboxes.add_port_awaiting_its_device_stream_format(
                "audio",
                crate::iceoryx2::DeliveryProfile::ORDERED_DEPTH,
                crate::iceoryx2::ReadMode::ReadNextInOrder,
            )
        });

        let refusal = the_refusal_once_its_first_builds_landed_of(&node)
            .expect_err("nothing settled the sentinel")
            .to_string();

        assert!(
            refusal.contains("match_device")
                && refusal.contains("first build of a")
                && refusal.contains("audio"),
            "the refusal must name the sentinel, where it resolves, and the port; got {refusal}"
        );
    }

    #[test]
    fn a_node_whose_first_builds_settled_its_contract_is_not_refused() {
        let node = a_device_matched_audio_consumer_whose_port_is(|mailboxes| {
            mailboxes.add_port_awaiting_its_device_stream_format(
                "audio",
                crate::iceoryx2::DeliveryProfile::ORDERED_DEPTH,
                crate::iceoryx2::ReadMode::ReadNextInOrder,
            );
            mailboxes
                .settle_a_ports_device_matched_audio_window_contract(
                    "audio",
                    &crate::iceoryx2::AudioWindowContractMatchingADeviceStream {
                        device_stream_format: crate::core::context::AudioStreamFormat {
                            sample_rate: 48_000,
                            channels: 2,
                            sample_format: crate::core::context::AudioSampleFormat::F32,
                        },
                        window_size_in_per_channel_samples: 480,
                        hop_in_per_channel_samples: 480,
                    },
                )
                .expect("a device format settles the contract");
        });

        the_refusal_once_its_first_builds_landed_of(&node)
            .expect("a settled port is not a wiring error");
    }

    #[test]
    fn a_node_holding_no_input_mailboxes_is_not_refused() {
        use crate::core::nodes::GeneratedNode;

        crate::core::test_support::ensure_test_mocks_registered();
        let node = NodeInstance::new(Box::new(
            crate::core::test_support::MockOutputOnlyNode::Node::from_config(Default::default())
                .expect("the mock constructs from its default config"),
        ));

        the_refusal_once_its_first_builds_landed_of(&node)
            .expect("a node with no input mailboxes has no sentinel to settle");
    }

    /// What `node`, whose body declared no computed value, is refused for once its first builds
    /// landed, which they did as its body ran.
    fn the_refusal_once_its_first_builds_landed_of(node: &NodeInstance) -> Result<()> {
        let (_shutdown_tx, shutdown_rx) = crossbeam_channel::bounded(1);
        refuse_a_port_its_first_builds_left_awaiting_its_device_stream_format(
            node.iceoryx2_input_mailboxes_inner(),
            &Arc::new(ObservableNodeState::new(NodeState::Idle)),
            &shutdown_rx,
            &a_device_matched_node_type(),
            &NodeRunId::from("test.device-matched"),
        )
        .map(|watch| {
            assert!(
                watch.is_none(),
                "a node whose first builds landed is not watched"
            );
        })
    }

    fn a_device_matched_node_type() -> streamlib_node_schema::NodeClassImportPath {
        crate::core::test_support::MockDeviceMatchedAudioConsumerNode::Node::node_class_import_path(
        )
    }

    /// The `match_device` mock, with its input mailboxes put into whatever state
    /// `arrange` leaves them in.
    fn a_device_matched_audio_consumer_whose_port_is(
        arrange: impl FnOnce(&crate::iceoryx2::InputMailboxesInner),
    ) -> NodeInstance {
        use crate::core::nodes::GeneratedNode;

        crate::core::test_support::ensure_test_mocks_registered();
        let mut node = NodeInstance::new(Box::new(
            crate::core::test_support::MockDeviceMatchedAudioConsumerNode::Node::from_config(
                Default::default(),
            )
            .expect("the mock constructs from its default config"),
        ));
        node.install_iceoryx2_resources()
            .expect("the mock accepts its iceoryx2 resources");
        arrange(
            &node
                .iceoryx2_input_mailboxes_inner()
                .expect("a windowed consumer holds input mailboxes"),
        );
        node
    }

    #[test]
    fn untrusted_tier_gate_refuses_and_marks_error() {
        let state = Arc::new(ObservableNodeState::new(NodeState::Idle));
        let proc_id = NodeRunId::from("test.untrusted");
        let grant = full_access_grant_or_fail_the_node_as_untrusted(
            IsolationTier::Untrusted,
            &state,
            &proc_id,
            "setup()",
        );
        assert!(
            grant.is_none(),
            "untrusted tier must not yield a FullAccess grant"
        );
        assert_eq!(
            state.current(),
            NodeState::Error,
            "the refused untrusted setup must mark the node Error"
        );
        assert_eq!(
            state.failure().map(|failure| failure.cause.on_the_wire()),
            Some(DiagnosticKindOnTheWire::NodeIsolationTierUntrusted)
        );
    }

    /// A node whose thread panics, in its setup or a frame, fails for good as panicked, with
    /// what the panic said; a thread that ends without one leaves the node's state alone.
    ///
    /// Mental-revert: without the catch the panic ends the thread and the node reads as
    /// running forever.
    #[test]
    fn a_node_whose_thread_panics_fails_as_panicked() {
        let state = ObservableNodeState::new(NodeState::Running);
        fail_the_node_as_panicked_when_its_thread_panics(
            &NodeRunId::from("Pcamera"),
            &state,
            || panic!("index out of bounds: the len is 3 but the index is 7"),
        );
        assert_eq!(state.current(), NodeState::Error);
        let failure = state.failure().expect("the panic is the failure");
        assert_eq!(
            failure.cause.on_the_wire(),
            DiagnosticKindOnTheWire::NodePanicked
        );
        assert_eq!(
            failure.words,
            "its thread panicked: index out of bounds: the len is 3 but the index is 7"
        );

        let ended_cleanly = ObservableNodeState::new(NodeState::Running);
        fail_the_node_as_panicked_when_its_thread_panics(
            &NodeRunId::from("Pcamera"),
            &ended_cleanly,
            || {},
        );
        assert_eq!(ended_cleanly.current(), NodeState::Running);
        assert_eq!(ended_cleanly.failure(), None);
    }

    #[test]
    fn trusted_tier_gate_yields_grant_and_leaves_state() {
        let state = Arc::new(ObservableNodeState::new(NodeState::Idle));
        let proc_id = NodeRunId::from("test.trusted");
        let grant = full_access_grant_or_fail_the_node_as_untrusted(
            IsolationTier::TrustedInstalled,
            &state,
            &proc_id,
            "setup()",
        );
        assert!(
            grant.is_some(),
            "trusted tier must yield a FullAccess grant"
        );
        assert_eq!(
            state.current(),
            NodeState::Idle,
            "the trusted path must not touch node state"
        );
    }

    fn gpu_or_skip(test_name: &str) -> Option<GpuContext> {
        match GpuContext::init_for_platform_sync() {
            Ok(gpu) => Some(gpu),
            Err(e) => {
                eprintln!("{test_name}: no GPU device ({e}) — skipping");
                None
            }
        }
    }

    /// Regression for #867 — subprocess host setup must not hold the
    /// escalate gate against a concurrent escalate from the
    /// bridge's escalate worker.
    ///
    /// Reproduces the deadlock the engine fix prevents: a setup body
    /// (simulating a subprocess host's `__generated_setup` IPC wait)
    /// blocks on another thread that's trying to acquire its own
    /// `sandbox.escalate` (simulating the bridge's escalate worker). With
    /// the fix, `run_setup_phase` for `Python` / `TypeScript` skips
    /// the outer wrap so the concurrent escalate proceeds and the
    /// setup body completes. Mentally revert the runtime branch
    /// (always wrap in `sandbox.escalate`) — this test hangs past
    /// the 5-second timeout and fails.
    #[test]
    fn subprocess_host_setup_phase_does_not_block_concurrent_escalate() {
        const TEST: &str = "subprocess_host_setup_phase_does_not_block_concurrent_escalate";
        let Some(gpu) = gpu_or_skip(TEST) else {
            return;
        };

        let runtime = NodeRuntime::Python;
        let gpu_handle = gpu.clone();
        let result = run_setup_phase(runtime.clone(), &gpu, || {
            let sandbox = GpuContextLimitedAccess::new(gpu_handle);
            let (done_tx, done_rx) = mpsc::channel();
            thread::spawn(move || {
                let inner = sandbox.escalate(|_full| Ok::<(), Error>(()));
                let _ = done_tx.send(inner);
            });
            done_rx
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| {
                    Error::Runtime(format!(
                        "{TEST}: concurrent escalate did not complete within 5s \
                         (runtime={runtime:?}) — outer setup-phase wrap is holding \
                         node_setup_lock against the bridge's escalate worker \
                         (#867)"
                    ))
                })?
                .map_err(|e| Error::Runtime(format!("{TEST}: inner escalate failed: {e}")))
        });
        result.unwrap_or_else(|e| panic!("{TEST} (runtime={runtime:?}): {e}"));
    }

    /// Mirror of [`subprocess_host_setup_phase_does_not_block_concurrent_escalate`]
    /// for the Rust-runtime arm.
    ///
    /// The historical Rust-branch wrap held the escalate gate around
    /// every `setup_body`, so a concurrent escalate from another
    /// thread blocked until the body returned. [`run_setup_phase`] is
    /// a passthrough for every runtime, and a concurrent escalate
    /// from inside the body must complete promptly because no other
    /// gate-holder exists.
    ///
    /// Mentally revert the [`run_setup_phase`] change (re-add the
    /// outer `sandbox.escalate(...)` wrap) — this test hangs past
    /// the 500ms inner timeout because the wrap would re-acquire the
    /// gate held by the inner thread.
    #[test]
    fn rust_node_setup_phase_does_not_hold_gate_against_concurrent_escalate() {
        const TEST: &str = "rust_node_setup_phase_does_not_hold_gate_against_concurrent_escalate";
        let Some(gpu) = gpu_or_skip(TEST) else {
            return;
        };

        let gpu_handle = gpu.clone();
        let result = run_setup_phase(NodeRuntime::Rust, &gpu, || {
            let sandbox = GpuContextLimitedAccess::new(gpu_handle);
            let (done_tx, done_rx) = mpsc::channel();
            thread::spawn(move || {
                let inner = sandbox.escalate(|_full| Ok::<(), Error>(()));
                let _ = done_tx.send(inner);
            });
            done_rx
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| {
                    Error::Runtime(format!(
                        "{TEST}: concurrent escalate did not complete within 5s — \
                         run_setup_phase's Rust arm appears to be holding the \
                         escalate gate against a worker-thread escalate dispatch \
                         (regression of #1072 — gate management belongs in \
                         NodeInstance::setup, not run_setup_phase)"
                    ))
                })?
                .map_err(|e| Error::Runtime(format!("{TEST}: inner escalate failed: {e}")))
        });
        result.unwrap_or_else(|e| panic!("{TEST}: {e}"));
    }
}
