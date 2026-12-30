// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::core::RuntimeContext;
use crate::core::child_process_restart_backoff::{
    CHILD_PROCESS_RUN_THAT_RESETS_THE_RESTART_BACKOFF, ChildProcessRestartBackoff,
};
use crate::core::context::{BeatTickPublishedAfter, ProjectClock};
use crate::core::context::{
    FullAccessGrant, IsolationTier, RuntimeContextFullAccess, RuntimeContextLimitedAccess,
};
use crate::core::execution::node_scheduling_loop::{
    NodeSchedulingLoopControl, NodeSchedulingLoopHost, RawWaitedDescriptor,
    run_continuous_scheduling_loop_on_its_project_clock,
    run_continuous_scheduling_loop_on_real_time, run_reactive_scheduling_loop,
};
#[cfg(windows)]
use crate::core::execution::readable_descriptor_wait::wait_until_any_is_readable;
use crate::core::execution::readable_wake_descriptor::{
    OwnedWaitedDescriptor, raw_waited_descriptor_of,
};
use crate::core::execution::{ExecutionConfig, ProcessExecution};
use crate::core::graph::{
    NodeFailure, NodeFailureCause, NodeRunId, ObservableNodeState, StepProgressOfOneNode,
};
use crate::core::nodes::{NodeInstance, NodeState};

mod links_an_end_refused_wired_again;
use links_an_end_refused_wired_again::{
    RetriesOfTheLinksARunningFarSideRefused, ask_for_each_link_an_end_refused_to_be_wired_again,
};

#[tracing::instrument(name = "node.lifecycle", skip(node, shutdown_rx, shutdown_wake_fd, state, step_progress, exec_config, runtime_ctx), fields(node_run_id = %id, isolation_tier = isolation_tier.as_str()))]
pub fn run_node_loop(
    id: NodeRunId,
    node: Arc<Mutex<NodeInstance>>,
    shutdown_rx: crossbeam_channel::Receiver<()>,
    shutdown_wake_fd: Option<OwnedWaitedDescriptor>,
    state: Arc<ObservableNodeState>,
    step_progress: Arc<StepProgressOfOneNode>,
    exec_config: ExecutionConfig,
    runtime_ctx: RuntimeContext,
    isolation_tier: IsolationTier,
) {
    tracing::info!(
        "[{}] Thread started ({})",
        id,
        exec_config.execution.description()
    );

    match exec_config.execution {
        ProcessExecution::Continuous { interval_ms } => {
            let mut host = scheduling_loop_host_on_this_thread(
                &id,
                &node,
                &shutdown_rx,
                shutdown_wake_fd,
                &runtime_ctx,
                &state,
                &step_progress,
            );
            if step_progress.stands_outside_the_step_barrier() {
                run_continuous_scheduling_loop_on_real_time(&mut host, interval_ms);
            } else {
                run_continuous_scheduling_loop_on_its_project_clock(
                    &mut host,
                    &*runtime_ctx.project_clock,
                    interval_ms,
                );
            }
            tracing::info!("[{}] Received shutdown signal", id);
        }
        ProcessExecution::Reactive => {
            let mut host = scheduling_loop_host_on_this_thread(
                &id,
                &node,
                &shutdown_rx,
                shutdown_wake_fd,
                &runtime_ctx,
                &state,
                &step_progress,
            );
            run_reactive_scheduling_loop(id.as_str(), &mut host, &*runtime_ctx.project_clock);
        }
        ProcessExecution::Manual => {
            run_manual_mode(
                &id,
                &node,
                &shutdown_rx,
                &state,
                &runtime_ctx,
                isolation_tier,
            );
        }
    }

    match isolation_tier.grant_full_access() {
        Some(full_access_grant) => {
            tracing::info!("[{}] Invoking teardown()...", id);
            let full_ctx = RuntimeContextFullAccess::new(&runtime_ctx, full_access_grant);
            let mut guard = node.lock();
            match guard.teardown(&full_ctx) {
                Ok(()) => tracing::info!("[{}] teardown() completed successfully", id),
                Err(e) => tracing::warn!("[{}] teardown() failed: {}", id, e),
            }
        }
        None => {
            tracing::debug!(
                "[{}] Untrusted isolation tier ({}): skipping in-process teardown()",
                id,
                isolation_tier.as_str(),
            );
        }
    }

    // A failure found only as the node was torn down, as a batch of its GPU
    // work found failed then is, ends the node failed rather than stopped.
    let failure_found_at_teardown = node.lock().failure_the_node_reported_of_itself();
    match failure_found_at_teardown {
        Some(NodeFailure { cause, words }) => {
            if state.fail_as_unless_already_failed(cause, words.clone()) {
                tracing::error!("[{}] the node failed itself: {}", id, words);
            }
        }
        None => state.transition_to_unless_already_failed(NodeState::Stopped),
    }
    tracing::info!("[{}] Thread stopped", id);
}

struct NodeSchedulingLoopHostOnAnEngineThread<'a, Process> {
    node: &'a Arc<Mutex<NodeInstance>>,
    shutdown_rx: &'a crossbeam_channel::Receiver<()>,
    /// Owned for as long as the loop runs, which registers it by its raw fd.
    shutdown_wake_fd: Option<OwnedWaitedDescriptor>,
    project_clock: &'a ProjectClock,
    step_progress: &'a StepProgressOfOneNode,
    process: Process,
}

impl<Process> NodeSchedulingLoopHost for NodeSchedulingLoopHostOnAnEngineThread<'_, Process>
where
    Process: FnMut(bool),
{
    fn process(&mut self, counted_on_the_step_ledger: bool) {
        (self.process)(counted_on_the_step_ledger);
    }

    fn note_step_finished(&mut self, step_index: u64) {
        self.step_progress.note_step_finished(step_index);
        self.project_clock.note_step_progress();
    }

    fn input_mailboxes(&self) -> Option<Arc<crate::iceoryx2::InputMailboxesInner>> {
        self.node.lock().iceoryx2_input_mailboxes_inner()
    }

    fn output_writer(&self) -> Option<Arc<crate::iceoryx2::OutputWriterInner>> {
        self.node.lock().iceoryx2_output_writer_inner()
    }

    fn control_arrival_fd(&self) -> Option<RawWaitedDescriptor> {
        self.shutdown_wake_fd.as_ref().map(raw_waited_descriptor_of)
    }

    fn take_arrived_control(&mut self) -> NodeSchedulingLoopControl {
        if self.shutdown_rx.try_recv().is_ok() {
            NodeSchedulingLoopControl::Stop
        } else {
            NodeSchedulingLoopControl::KeepRunning
        }
    }

    /// Only a shutdown makes the wake fd readable, and it stays readable.
    fn take_the_control_its_fd_announced(&mut self) -> NodeSchedulingLoopControl {
        NodeSchedulingLoopControl::Stop
    }

    fn after_a_signal_interrupted_a_wait(&mut self) -> NodeSchedulingLoopControl {
        NodeSchedulingLoopControl::KeepRunning
    }

    fn wait_on_the_machine_clock_or_a_control(
        &mut self,
        machine_wait: Duration,
    ) -> NodeSchedulingLoopControl {
        // Windows ends a channel's wait on its system tick, late by up to that.
        #[cfg(windows)]
        if let Some(shutdown_wake) = self.control_arrival_fd()
            && let Ok(found) = wait_until_any_is_readable(&[shutdown_wake], machine_wait)
        {
            return if found.is_empty() {
                NodeSchedulingLoopControl::KeepRunning
            } else {
                self.take_the_control_its_fd_announced()
            };
        }
        match self.shutdown_rx.recv_timeout(machine_wait) {
            Ok(()) => NodeSchedulingLoopControl::Stop,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                NodeSchedulingLoopControl::KeepRunning
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                let _ = crossbeam_channel::after(machine_wait).recv();
                NodeSchedulingLoopControl::KeepRunning
            }
        }
    }

    fn wait_for_a_step_opened_after(
        &mut self,
        after: Option<u64>,
        longest_wait: Duration,
    ) -> Option<u64> {
        self.project_clock.wait_for_a_step_opened_to_depth_after(
            after,
            || self.step_progress.depth_in_each_step(),
            longest_wait,
        )
    }

    fn wait_for_a_beat_tick_published_after(
        &mut self,
        after: Option<i64>,
        longest_wait: Duration,
    ) -> BeatTickPublishedAfter {
        self.project_clock
            .wait_for_a_beat_tick_published_after(after, longest_wait)
    }

    fn beat_inbound_link_ids(&self) -> Option<Arc<[String]>> {
        self.step_progress.beat_inbound_link_ids()
    }

    fn note_whether_it_follows_the_steps(&mut self, follows_the_steps: bool) {
        self.step_progress
            .note_whether_it_follows_the_steps(follows_the_steps);
        self.project_clock.note_step_progress();
    }
}

fn dispatch_process_counted_on_the_step_ledger(
    id: &NodeRunId,
    node: &Arc<Mutex<NodeInstance>>,
    runtime_ctx: &RuntimeContext,
    state: &ObservableNodeState,
    step_progress: &StepProgressOfOneNode,
    counted_on_the_step_ledger: bool,
) {
    let counted = counted_on_the_step_ledger && !runtime_ctx.project_clock.spec_is_real();
    {
        let _callback_in_flight = counted.then(|| step_progress.callback_in_flight());
        dispatch_process(id, node, runtime_ctx, state);
    }
    if counted {
        runtime_ctx.project_clock.note_step_progress();
    }
}

fn scheduling_loop_host_on_this_thread<'a>(
    id: &'a NodeRunId,
    node: &'a Arc<Mutex<NodeInstance>>,
    shutdown_rx: &'a crossbeam_channel::Receiver<()>,
    shutdown_wake_fd: Option<OwnedWaitedDescriptor>,
    runtime_ctx: &'a RuntimeContext,
    state: &'a ObservableNodeState,
    step_progress: &'a StepProgressOfOneNode,
) -> NodeSchedulingLoopHostOnAnEngineThread<'a, impl FnMut(bool)> {
    NodeSchedulingLoopHostOnAnEngineThread {
        node,
        shutdown_rx,
        shutdown_wake_fd,
        project_clock: &runtime_ctx.project_clock,
        step_progress,
        process: move |counted_on_the_step_ledger| {
            dispatch_process_counted_on_the_step_ledger(
                id,
                node,
                runtime_ctx,
                state,
                step_progress,
                counted_on_the_step_ledger,
            )
        },
    }
}

fn run_manual_mode(
    id: &NodeRunId,
    node: &Arc<Mutex<NodeInstance>>,
    shutdown_rx: &crossbeam_channel::Receiver<()>,
    state: &Arc<ObservableNodeState>,
    runtime_ctx: &RuntimeContext,
    isolation_tier: IsolationTier,
) {
    let Some(start_grant) =
        full_access_grant_or_fail_the_node_as_untrusted(isolation_tier, state, id, "start()")
    else {
        return;
    };
    tracing::info!("[{}] Invoking start()...", id);
    {
        let full_ctx = RuntimeContextFullAccess::new(runtime_ctx, start_grant);
        let mut guard = node.lock();
        match guard.start(&full_ctx) {
            Ok(()) => tracing::info!("[{}] start() completed successfully", id),
            Err(e) => {
                tracing::error!("[{}] start() failed: {}", id, e);
                state.fail_as(
                    NodeFailureCause::StartFailed,
                    format!("start() failed: {e}"),
                );
                return;
            }
        }
    }

    // Wait for shutdown signal - this thread is just a lifecycle manager
    // Real work happens on OS-managed callback threads
    let mut already_reported_failure = false;
    let mut restart_backoff = ChildProcessRestartBackoff::new();
    let mut current_helper_process_started_at = Instant::now();
    let mut next_helper_process_restart_at: Option<Instant> = None;
    let mut helper_process_stopped_answering_at: Option<Instant> = None;
    let mut retries_of_the_links_a_running_far_side_refused =
        RetriesOfTheLinksARunningFarSideRefused::new();
    let output_writer = node.lock().iceoryx2_output_writer_inner();

    loop {
        // Check for shutdown
        if shutdown_rx.try_recv().is_ok() {
            tracing::info!("[{}] Received shutdown signal", id);
            break;
        }

        // A manual node writes from its own threads, so this loop sends each kept last
        // message to a reader that connected after it while the node runs.
        if let Some(output_writer) = output_writer.as_ref() {
            output_writer.send_each_kept_message_to_a_reader_it_missed();
        }

        if let Some(restart_at) = next_helper_process_restart_at {
            if Instant::now() >= restart_at {
                next_helper_process_restart_at = None;
                match restart_the_out_of_process_helper_that_died(
                    id,
                    node,
                    runtime_ctx,
                    isolation_tier,
                ) {
                    Ok(()) => {
                        state.note_a_helper_process_restart();
                        current_helper_process_started_at = Instant::now();
                        helper_process_stopped_answering_at = None;
                        // The links the helper that died never opened are refused; the new
                        // one is set up, so each is wired again now.
                        ask_for_each_link_an_end_refused_to_be_wired_again(id, runtime_ctx);
                        retries_of_the_links_a_running_far_side_refused =
                            RetriesOfTheLinksARunningFarSideRefused::new();
                        state.transition_to_only_from(NodeState::Restarting, NodeState::Running);
                    }
                    Err(_) if shutdown_rx.try_recv().is_ok() => {
                        tracing::info!(
                            "[{}] Received shutdown signal while its helper process restarted",
                            id
                        );
                        break;
                    }
                    Err(restart_refusal) => {
                        if let Some(NodeFailure { cause, words }) =
                            node.lock().failure_the_node_reported_of_itself()
                        {
                            tracing::error!("[{}] the node failed itself: {}", id, words);
                            state.fail_as(cause, words);
                            already_reported_failure = true;
                        } else {
                            next_helper_process_restart_at = after_a_helper_process_death(
                                id,
                                state,
                                &mut restart_backoff,
                                HelperProcessRunEnd::NotRestarted(restart_refusal.to_string()),
                                Duration::ZERO,
                            );
                            already_reported_failure = next_helper_process_restart_at.is_none();
                        }
                    }
                }
            }
        } else if !already_reported_failure {
            let (
                failure_the_node_reported_of_itself,
                has_failed_unrecoverably,
                why_the_helper_process_died_on_its_own,
                why_process_is_raising_as_its_helper_reports,
                why_the_node_is_not_ready_as_its_helper_reports,
                node_contents_as_its_helper_reports,
                node_background_work_as_its_helper_reports,
                its_helper_reports_whether_the_node_is_ready,
                its_far_side_holds_a_link_it_refused,
            ) = {
                let mut node = node.lock();
                node.detect_and_clean_up_after_an_out_of_process_helper_that_died();
                let link_wiring = node.out_of_process_link_wiring();
                (
                    node.failure_the_node_reported_of_itself(),
                    node.has_failed_unrecoverably(),
                    node.why_the_out_of_process_helper_died_on_its_own(),
                    node.why_process_is_raising_as_its_helper_reports(),
                    node.why_the_node_is_not_ready_as_its_helper_reports(),
                    node.node_contents_as_its_helper_reports(),
                    node.node_background_work_as_its_helper_reports(),
                    link_wiring.is_some(),
                    link_wiring
                        .is_some_and(|link_wiring| link_wiring.holds_a_link_its_far_side_refused()),
                )
            };
            state.note_why_process_is_raising(why_process_is_raising_as_its_helper_reports);
            if its_helper_reports_whether_the_node_is_ready {
                state.note_why_the_node_is_not_ready(
                    why_the_node_is_not_ready_as_its_helper_reports,
                );
                state.note_the_contents_of_the_node(node_contents_as_its_helper_reports);
                state.keep_the_background_work_its_helper_reports(
                    node_background_work_as_its_helper_reports,
                );
            }
            match (
                failure_the_node_reported_of_itself,
                has_failed_unrecoverably,
                why_the_helper_process_died_on_its_own,
            ) {
                // A node that failed itself is not started again, even when
                // its helper exits after saying so.
                (Some(NodeFailure { cause, words }), _, _) => {
                    tracing::error!("[{}] the node failed itself: {}", id, words);
                    state.fail_as(cause, words);
                    already_reported_failure = true;
                }
                (None, _, Some(exit_reason)) => {
                    helper_process_stopped_answering_at = None;
                    next_helper_process_restart_at = after_a_helper_process_death(
                        id,
                        state,
                        &mut restart_backoff,
                        HelperProcessRunEnd::Died(exit_reason),
                        current_helper_process_started_at.elapsed(),
                    );
                    already_reported_failure = next_helper_process_restart_at.is_none();
                }
                (None, true, None) => {
                    // A helper that is exiting closes its escalate socket
                    // before its process can be collected; only one still
                    // there after the grace has stopped answering.
                    let stopped_answering_at =
                        *helper_process_stopped_answering_at.get_or_insert_with(Instant::now);
                    if stopped_answering_at.elapsed()
                        >= GRACE_FOR_A_HELPER_PROCESS_TO_EXIT_AFTER_ITS_ESCALATE_SOCKET_CLOSED
                    {
                        tracing::error!("[{}] Node failed unrecoverably", id);
                        state.fail_as(
                            NodeFailureCause::HelperProcessStoppedAnswering,
                            "its helper process stopped answering the engine",
                        );
                        already_reported_failure = true;
                    }
                }
                (None, false, None) => {
                    if retries_of_the_links_a_running_far_side_refused
                        .a_retry_is_due(its_far_side_holds_a_link_it_refused, Instant::now())
                    {
                        ask_for_each_link_an_end_refused_to_be_wired_again(id, runtime_ctx);
                    }
                }
            }
        }

        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    // Call stop() - stops callbacks and waits for in-flight work. Privileged
    // ctx. Reuse the same trust-axis gate as start(): reaching here means
    // start() ran under a trusted grant, so a fresh grant is available for the
    // symmetric stop().
    match isolation_tier.grant_full_access() {
        Some(stop_grant) => {
            tracing::info!("[{}] Invoking stop()...", id);
            let full_ctx = RuntimeContextFullAccess::new(runtime_ctx, stop_grant);
            let mut guard = node.lock();
            match guard.stop(&full_ctx) {
                Ok(()) => tracing::info!("[{}] stop() completed successfully", id),
                Err(e) => tracing::warn!("[{}] stop() failed: {}", id, e),
            }
        }
        None => {
            tracing::debug!(
                "[{}] Untrusted isolation tier ({}): skipping in-process stop()",
                id,
                isolation_tier.as_str(),
            );
        }
    }
}

/// How long a helper process whose escalate socket closed gets to exit before
/// it is taken to have stopped answering rather than to be dying.
const GRACE_FOR_A_HELPER_PROCESS_TO_EXIT_AFTER_ITS_ESCALATE_SOCKET_CLOSED: Duration =
    Duration::from_secs(5);

/// The full access `isolation_tier` grants the node `node_run_id` for its privileged
/// `privileged_call`, or none, the node failed for good as untrusted, when the tier grants none:
/// an in-process privileged call belongs behind the subprocess sandbox.
pub(crate) fn full_access_grant_or_fail_the_node_as_untrusted(
    isolation_tier: IsolationTier,
    state: &ObservableNodeState,
    node_run_id: &NodeRunId,
    privileged_call: &str,
) -> Option<FullAccessGrant> {
    let grant = isolation_tier.grant_full_access();
    if grant.is_none() {
        tracing::warn!(
            "[{node_run_id}] Untrusted isolation tier ({}): in-process FullAccess denied by \
             construction — refusing privileged {privileged_call} (belongs behind the subprocess \
             sandbox)",
            isolation_tier.as_str(),
        );
        state.fail_as(
            NodeFailureCause::IsolationTierUntrusted,
            format!(
                "refused: untrusted isolation tier {} — privileged {privileged_call} belongs \
                 behind the subprocess sandbox",
                isolation_tier.as_str()
            ),
        );
    }
    grant
}

fn restart_the_out_of_process_helper_that_died(
    id: &NodeRunId,
    node: &Arc<Mutex<NodeInstance>>,
    runtime_ctx: &RuntimeContext,
    isolation_tier: IsolationTier,
) -> crate::core::Result<()> {
    let restart_grant = isolation_tier.grant_full_access().ok_or_else(|| {
        crate::core::Error::Runtime(format!(
            "[{id}] untrusted isolation tier ({}): no full access to restart its helper process",
            isolation_tier.as_str()
        ))
    })?;
    let full_ctx = RuntimeContextFullAccess::new(runtime_ctx, restart_grant);
    let promotion_awaited = node
        .lock()
        .ask_to_promote_the_function_node_that_lost_the_helper_that_died(&full_ctx);
    if let Some(promotion_awaited) = promotion_awaited {
        promotion_awaited.wait_until_it_settles();
    }
    node.lock()
        .restart_the_out_of_process_helper_that_died(&full_ctx)
}

/// How a node's helper process stopped running.
#[derive(Debug, Clone, PartialEq, Eq)]
enum HelperProcessRunEnd {
    /// It died, for the reason given.
    Died(String),
    /// It had died, and a new one could not be started, for the refusal given.
    NotRestarted(String),
}

fn after_a_helper_process_death(
    id: &NodeRunId,
    state: &ObservableNodeState,
    restart_backoff: &mut ChildProcessRestartBackoff,
    run_end: HelperProcessRunEnd,
    run_before_the_death: Duration,
) -> Option<Instant> {
    let (cause, how_it_ended, reason) = match run_end {
        HelperProcessRunEnd::Died(exit_reason) => (
            NodeFailureCause::HelperProcessKeepsDying,
            "died",
            exit_reason,
        ),
        HelperProcessRunEnd::NotRestarted(restart_refusal) => (
            NodeFailureCause::HelperProcessNotRestarted,
            "could not be started again",
            restart_refusal,
        ),
    };
    let restart_wait = restart_backoff
        .wait_before_starting_again_after_a_death_ending_a_run_of(run_before_the_death);
    state.note_a_helper_process_death(reason.clone());
    if restart_backoff.has_reached_the_crash_loop_limit_of_a_child_running_user_code() {
        let deaths_in_a_row = restart_backoff.deaths_in_a_row_before_a_healthy_run();
        tracing::error!(
            "[{id}] its helper process ended {deaths_in_a_row} times in a row, each within \
             {}s of starting, and last {how_it_ended}; giving up on it: {reason}",
            CHILD_PROCESS_RUN_THAT_RESETS_THE_RESTART_BACKOFF.as_secs(),
        );
        state.fail_as(
            cause,
            format!(
                "its helper process ended {deaths_in_a_row} times in a row, each within {}s of \
                 starting, and last {how_it_ended}: {reason}",
                CHILD_PROCESS_RUN_THAT_RESETS_THE_RESTART_BACKOFF.as_secs(),
            ),
        );
        return None;
    }
    tracing::warn!(
        "[{id}] its helper process {how_it_ended} ({reason}); a new one starts in {restart_wait:?}"
    );
    state.transition_to(NodeState::Restarting);
    Some(Instant::now() + restart_wait)
}

fn dispatch_process(
    id: &NodeRunId,
    node: &Arc<Mutex<NodeInstance>>,
    runtime_ctx: &RuntimeContext,
    state: &ObservableNodeState,
) {
    let limited_ctx = RuntimeContextLimitedAccess::new(runtime_ctx);
    let mut guard = node.lock();
    match runtime_ctx.record_a_run_of_its_node(|| guard.process(&limited_ctx)) {
        Ok(()) => state.note_that_process_ran_cleanly(),
        Err(e) => {
            tracing::warn!("[{}] process() failed: {}", id, e);
            state.note_that_process_raised(|| format!("process() failed: {e}"));
        }
    }
}

#[cfg(test)]
mod tests;
