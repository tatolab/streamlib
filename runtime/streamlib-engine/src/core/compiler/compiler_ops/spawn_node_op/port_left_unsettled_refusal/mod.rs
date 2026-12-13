// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The refusal of a node's input port left awaiting the format of its device stream once every
//! computed value of the node has its first value: checked as the node sets up, and watched while
//! it runs when one of its first builds failed.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::core::graph::{
    FirstBuildsOfItsComputedValues, NodeFailureCause, NodeRunId, ObservableNodeState,
};
use crate::core::nodes::NodeState;

/// How long the wait for a node's first builds sleeps between two looks at them.
const A_LOOK_AT_THE_FIRST_BUILDS_EVERY: std::time::Duration = std::time::Duration::from_millis(2);

/// How long the watch on a node one of whose first builds failed sleeps between two looks at its
/// builds; it may watch for as long as the node runs, so it looks less often than the wait at
/// setup.
const A_LOOK_AFTER_A_FAILED_FIRST_BUILD_EVERY: std::time::Duration =
    std::time::Duration::from_millis(10);

/// Refuse the first port of `input_mailboxes` still awaiting the format of its node's device
/// project once every computed value of the node has its first value, since the build that opens
/// the device a node's inputs name settles the port as it opens it. A node with no such port after
/// its body ran waits for nothing. Not refused now: a node shut down while it waits, and a node
/// one of whose first builds failed for good, whose device may be what failed it and which shows
/// that failure; that one is watched instead, and refused once the build lands, after an input
/// changes, without settling the port.
pub(super) fn refuse_a_port_its_first_builds_left_awaiting_its_device_stream_format(
    input_mailboxes: Option<Arc<crate::iceoryx2::InputMailboxesInner>>,
    state: &Arc<ObservableNodeState>,
    shutdown_rx: &crossbeam_channel::Receiver<()>,
    node_type: &streamlib_node_schema::NodeClassImportPath,
    node_run_id: &NodeRunId,
) -> std::result::Result<Option<RefusalOnceAFailedFirstBuildLands>, String> {
    let Some(input_mailboxes) = input_mailboxes else {
        return Ok(None);
    };
    if the_refusal_of_a_port_left_unsettled(&input_mailboxes, node_type).is_none() {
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
    match the_refusal_of_a_port_left_unsettled(&input_mailboxes, node_type) {
        Some(words) => Err(words),
        None => Ok(None),
    }
}

/// The runtime's words for a node of type `node_type` failed for the first port of
/// `input_mailboxes` still awaiting its device stream's format once every computed value of the
/// node had its first value; none while no port awaits.
fn the_refusal_of_a_port_left_unsettled(
    input_mailboxes: &crate::iceoryx2::InputMailboxesInner,
    node_type: &streamlib_node_schema::NodeClassImportPath,
) -> Option<String> {
    let port = input_mailboxes
        .input_ports_still_awaiting_their_device_stream_format()
        .into_iter()
        .min()?;
    Some(format!(
        "a port left unsettled once every computed value had its first value: {}",
        crate::iceoryx2::refuse_an_unsettled_match_device_sentinel(node_type, &port)
    ))
}

/// The watch on a running node one of whose first builds failed for good and which holds a port
/// awaiting its device stream's format: once every computed value has its first value, it fails
/// the node as `device_stream_format_never_settled` while the port still awaits, and ends when it
/// settled. Dropped as the node's thread ends, which ends the watch and waits it out, so it never
/// outlives the run it watches.
pub(super) struct RefusalOnceAFailedFirstBuildLands {
    run_ended: Arc<AtomicBool>,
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
        let run_ended = Arc::new(AtomicBool::new(false));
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
        self.run_ended.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

/// Until `run_ended`, look at the builds of the node whose state is `state` and, once every
/// computed value has its first value, fail it while it runs as
/// `device_stream_format_never_settled` when a port of `input_mailboxes` still awaits its device
/// project's format, or end the watch when none does.
fn refuse_the_port_once_every_computed_value_has_its_first_value(
    input_mailboxes: &crate::iceoryx2::InputMailboxesInner,
    state: &ObservableNodeState,
    node_type: &streamlib_node_schema::NodeClassImportPath,
    node_run_id: &NodeRunId,
    run_ended: &AtomicBool,
) {
    while !run_ended.load(Ordering::Acquire) {
        if state.first_builds_of_its_computed_values()
            == FirstBuildsOfItsComputedValues::EveryOneLanded
        {
            let Some(words) = the_refusal_of_a_port_left_unsettled(input_mailboxes, node_type)
            else {
                return;
            };
            if state.fail_as_while_running(NodeFailureCause::DeviceStreamFormatNeverSettled, &words)
            {
                tracing::error!("[{node_run_id}] {words}");
                return;
            }
            // A node not running yet is looked at again once it is; one stopping or failed for
            // another cause runs no more in this run.
            let now = state.current();
            if !now.is_before_setup_completed() && now != NodeState::Running {
                return;
            }
        }
        std::thread::park_timeout(A_LOOK_AFTER_A_FAILED_FIRST_BUILD_EVERY);
    }
}

#[cfg(test)]
mod tests;
