// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::{Duration, Instant};

use crate::core::compiler::NodeThreadKind;
use crate::core::compiler::compiler_ops::node_interpreter_shutdown_ladder::{
    HelperProcessShutdownLadder, HelperProcessShutdownOutcome, LifecycleReplyAwaited,
};
use crate::core::compiler::compiler_ops::subprocess_bridge::{
    ShutdownCommandsSent, refusal_of_a_link_into_a_helper_process_that_failed,
};
use crate::core::compiler::node_thread_shutdown::NodeThreadJoinBudgets;
use crate::core::nodes::{
    FunctionNodeCallUnderWayInTheFarSide, FunctionNodeThatOverranItsFarSidesFrameInterval,
};
use streamlib_ipc_types::FUNCTION_NODE_CALLS_OVERRUNNING_THE_FRAME_INTERVAL_BEFORE_IT_IS_NAMED;

use super::{NodeInterpreterSpawnHost, await_the_reply_to};

/// How long the engine waits on a helper process host's thread before it
/// abandons it, which bounds the host's wait on its bridges' threads.
const HOW_LONG_THE_ENGINE_WAITS_ON_A_HOSTS_THREAD: Duration =
    NodeThreadJoinBudgets::ENGINE_CHOSEN.budget_for(NodeThreadKind::HelperProcessHost);

/// How long a closing helper waits on the kernels still being built for it
/// before it leaves them to the engine: long enough for one about to finish.
const HOW_LONG_A_CLOSING_HELPER_WAITS_ON_ITS_KERNEL_BUILDS: Duration = Duration::from_millis(100);

impl NodeInterpreterSpawnHost {
    /// Stop treating the child as reachable: no lifecycle command is exchanged
    /// with it again, and every link wired into it from now on is refused.
    pub(super) fn give_up_on_the_helper_process(&mut self) {
        self.child_is_gone = true;
        self.link_wiring
            .refuse_every_later_link_because_the_far_side_is_gone(
                refusal_of_a_link_into_a_helper_process_that_failed(
                    &self.node_display_name,
                    &self.node_run_id,
                ),
            );
    }

    /// Ask the helper for both shutdown rungs at once: `stop` and `teardown`
    /// are sent together.
    ///
    /// Queued together and timed apart: a helper that misses its `stopped` —
    /// because a callback outran the budget and took the interrupt — already
    /// holds the command that runs its `teardown()`, so the interrupt costs it
    /// the bag in flight rather than its teardown.
    ///
    /// Idempotent, because the engine's `stop()` is not the only way onto the
    /// ladder: a helper interrupted while it was still importing never reached
    /// that hook, and it is owed a `teardown()` all the same.
    pub(super) fn ask_the_helper_to_stop_and_tear_down(&mut self) {
        if self.shutdown_was_already_asked_of_this_helper {
            return;
        }
        self.shutdown_was_already_asked_of_this_helper = true;
        // No channel is no failure to report: a helper whose crash was already
        // noticed had its bridge dropped then, and warning twice more about a
        // command nobody could have taken is the project of noise
        // `exchange_with_child` exists to avoid. A helper that is merely
        // unresponsive still has its bridge, and is still asked.
        if self.bridge.is_none() {
            return;
        }
        // Warned once rather than per command: a helper that did not take the
        // first will not take the second either, and one unusable child owes
        // one line, which is the posture `exchange_with_child` already keeps.
        let mut shutdown_commands_sent = ShutdownCommandsSent::default();
        let sent = self.sending_to_child(|bridge| {
            bridge.send_the_shutdown_commands(&mut shutdown_commands_sent)
        });
        self.shutdown_commands_sent = shutdown_commands_sent;
        if let Err(unreachable_helper) = sent {
            tracing::warn!(
                "[{}] its helper process did not take its shutdown commands: \
                 {unreachable_helper}",
                self.node_display_name,
            );
        }
    }

    /// Walk the shutdown ladder: a callback that outran its budget interrupted,
    /// `teardown()` given its five seconds, then the helper's whole process
    /// group down and the child reaped, and the threads of every bridge this
    /// host tore down joined.
    pub(super) fn stop_the_helper_process_on_the_shutdown_ladder(&mut self) {
        let ladder_began = Instant::now();
        self.ask_the_helper_to_stop_and_tear_down();
        let outcome = self.child.take().map(|child| {
            let bridge = self.bridge.as_ref();
            let shutdown_commands_sent = &self.shutdown_commands_sent;
            let node_display_name = &self.node_display_name;
            let ladder = HelperProcessShutdownLadder::taking_over(
                self.node_display_name.clone(),
                child,
                self.the_project_this_helper_belongs_to
                    .shutdown_escalation
                    .clone(),
            );
            let ladder = match bridge {
                // No process can send another a Ctrl-C it would take on Windows.
                Some(bridge) if cfg!(windows) => ladder
                    .interrupting_its_callback_by(|| bridge.ask_the_helper_to_interrupt_itself()),
                _ => ladder,
            };
            ladder.walk_every_rung(|command, slice| match bridge {
                Some(bridge) => await_the_reply_to(
                    node_display_name,
                    bridge,
                    shutdown_commands_sent,
                    command,
                    slice,
                ),
                None => LifecycleReplyAwaited::NoReplyCanArrive,
            })
        });
        self.close_the_engines_end_of_the_helper_process(outcome);
        self.join_the_threads_of_every_bridge_it_tore_down(
            HOW_LONG_THE_ENGINE_WAITS_ON_A_HOSTS_THREAD.saturating_sub(ladder_began.elapsed()),
        );
    }

    /// Join the threads of every bridge torn down while this host's setup
    /// failed: a node whose setup failed is never torn down, so nothing else
    /// joins them.
    pub(super) fn join_the_threads_of_every_bridge_its_failed_setup_tore_down(&mut self) {
        self.join_the_threads_of_every_bridge_it_tore_down(
            HOW_LONG_THE_ENGINE_WAITS_ON_A_HOSTS_THREAD,
        );
    }

    /// Join the threads of every bridge this host tore down, leaving the kernel
    /// builds that outlast it to the engine. Any other thread still running
    /// past `bound` is named in an error and waited on all the same, so this
    /// host's thread outlives it and the engine abandons that thread, leaving
    /// the GPU device alive beneath the bridge thread rather than tearing the
    /// driver down while it can still free GPU memory.
    pub(super) fn join_the_threads_of_every_bridge_it_tore_down(&mut self, bound: Duration) {
        let still_running = self
            .threads_of_its_torn_down_bridges
            .join_each_thread_ending_within(bound);
        let kernel_builds_left_running = self
            .threads_of_its_torn_down_bridges
            .leave_each_kernel_build_outlasting(
                HOW_LONG_A_CLOSING_HELPER_WAITS_ON_ITS_KERNEL_BUILDS,
                &self
                    .the_project_this_helper_belongs_to
                    .kernel_builds_left_running,
            );
        if kernel_builds_left_running > 0 {
            tracing::info!(
                "[{}] {kernel_builds_left_running} kernel build(s) still ran as its helper \
                 process ended; the engine lets each finish and drops what it built",
                self.node_display_name,
            );
        }
        if still_running.is_empty() {
            return;
        }
        tracing::error!(
            "[{}] ({}) its subprocess bridge thread(s) {} did not end within {}s of its \
             teardown; its host thread keeps waiting on them",
            self.node_display_name,
            self.node_run_id,
            still_running
                .iter()
                .map(|thread_name| format!("`{thread_name}`"))
                .collect::<Vec<_>>()
                .join(", "),
            bound.as_secs_f64(),
        );
        self.threads_of_its_torn_down_bridges.join_every_thread();
    }

    /// Tear this host's bridge down, if it has one, keeping its threads to join.
    pub(super) fn tear_its_bridge_down(&mut self) {
        if let Some(bridge) = self.bridge.take() {
            self.threads_of_its_torn_down_bridges
                .tear_down_keeping_its_threads(bridge);
        }
    }

    /// End a helper that named a function node for overrunning its frame
    /// interval, keeping the node for promotion as a crash's would be.
    pub(super) fn end_the_helper_whose_function_node_overran_its_frame_interval(
        &mut self,
        helper_process_id: u32,
        function_node_that_overran: FunctionNodeThatOverranItsFarSidesFrameInterval,
    ) {
        let FunctionNodeThatOverranItsFarSidesFrameInterval {
            function_node_id,
            function_node_name,
            longest_overrunning_call,
        } = function_node_that_overran;
        let frame_interval = self
            .frame_interval_its_helper_times_function_node_calls_against()
            .unwrap_or_default();
        tracing::error!(
            "[{}] function node `{function_node_name}` overran its island's {} ms frame interval \
             {FUNCTION_NODE_CALLS_OVERRUNNING_THE_FRAME_INTERVAL_BEFORE_IT_IS_NAMED} times \
             running; ending its helper process (pid={helper_process_id})",
            self.node_display_name,
            frame_interval.as_millis(),
        );
        let how_the_helper_process_ended = self
            .take_the_helper_process_group_down()
            .as_ref()
            .map(HelperProcessShutdownOutcome::how_the_helper_process_ended)
            .unwrap_or_else(|| "its helper process ended".to_string());
        self.why_the_helper_process_died_on_its_own = Some(format!(
            "function node `{function_node_name}` overran its island's {} ms frame interval \
             {FUNCTION_NODE_CALLS_OVERRUNNING_THE_FRAME_INTERVAL_BEFORE_IT_IS_NAMED} times \
             running, the longest call {} ms, so its helper process was ended. \
             {how_the_helper_process_ended} (pid={helper_process_id}).",
            frame_interval.as_millis(),
            longest_overrunning_call.as_millis(),
        ));
        self.function_node_call_that_lost_the_helper = (function_node_id != self.node_run_id)
            .then_some(FunctionNodeCallUnderWayInTheFarSide {
                function_node_id,
                function_node_name,
                call_started_at_monotonic_ns: 0,
                function_node_calls_under_way: 1,
            });
    }

    /// Take the group down with no cooperative rung at all — see
    /// [`HelperProcessShutdownLadder::skip_to_terminating_the_process_group`].
    pub(super) fn take_the_helper_process_group_down(
        &mut self,
    ) -> Option<HelperProcessShutdownOutcome> {
        let outcome = self.child.take().map(|child| {
            HelperProcessShutdownLadder::taking_over(
                self.node_display_name.clone(),
                child,
                self.the_project_this_helper_belongs_to
                    .shutdown_escalation
                    .clone(),
            )
            .skip_to_terminating_the_process_group()
        });
        self.close_the_engines_end_of_the_helper_process(outcome.clone());
        outcome
    }

    /// Let go of everything this end held for the helper, whichever way it went.
    ///
    /// Tearing the bridge down shuts the engine's end of the escalate socket, so a
    /// descendant that outlived the group kill can issue no privileged
    /// operation. The standard-output and standard-error readers are left
    /// running rather than closed: they are detached threads, so nothing waits
    /// on them, and a survivor's writes are still logged instead of raising
    /// SIGPIPE at it.
    pub(super) fn close_the_engines_end_of_the_helper_process(
        &mut self,
        outcome: Option<HelperProcessShutdownOutcome>,
    ) {
        self.give_up_on_the_helper_process();
        self.tear_its_bridge_down();
        self.link_wiring
            .helper_placed_node_loss_counts()
            .note_the_helper_of_the_latest_spawn_ended();
        self.link_wiring
            .keep_every_function_node_state_its_far_side_wrote();
        self.link_wiring
            .how_its_far_side_ran_each_function_node()
            .forget_every_raise_the_helper_reported();
        if let Some(HelperProcessShutdownOutcome::Reaped(exit_status)) = outcome {
            tracing::debug!(
                "[{}] helper process exited: {exit_status}",
                self.node_display_name
            );
            #[cfg(target_os = "macos")]
            self.surface_share_admission_of_the_helper_process.take();
        }
        if outcome.is_some() {
            self.reclaim_the_iceoryx2_nodes_the_helper_left();
        }
    }

    /// Reclaim the iceoryx2 nodes a helper left registered.
    ///
    /// A dead node holds its slot in every service it had opened, so a channel
    /// whose destination is gone keeps counting it against the cap until a
    /// sweep takes it out. Run at every helper exit and not only at a detected
    /// crash: a helper the ladder had to kill never finalized its interpreter,
    /// so its engine half never dropped the node either.
    ///
    /// The engine's own domain configuration, never the ambient one: the global
    /// lookup path would sweep another domain, or none.
    pub(super) fn reclaim_the_iceoryx2_nodes_the_helper_left(&self) {
        let Some(iceoryx2_domain_root) = self.iceoryx2_domain_root.as_deref() else {
            return;
        };
        match crate::iceoryx2::reclaim_dead_iceoryx2_nodes_in_engine_owned_domain(
            iceoryx2_domain_root,
        ) {
            Ok(reclaimed_node_count) if reclaimed_node_count > 0 => tracing::info!(
                "[{}] reclaimed {reclaimed_node_count} iceoryx2 node(s) its helper left",
                self.node_display_name,
            ),
            Ok(_) => {}
            Err(sweep_failure) => tracing::warn!(
                "[{}] could not reclaim the iceoryx2 nodes its helper left: {sweep_failure}",
                self.node_display_name,
            ),
        }
    }
}
