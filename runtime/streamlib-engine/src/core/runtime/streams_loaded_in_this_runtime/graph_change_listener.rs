// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::compiler::{Compiler, PendingOperation};
use crate::core::context::RuntimeContext;
use crate::core::error::Result;
use crate::core::graph::{
    Graph, GraphNodeWithComponents, NodeRunId, ObservableNodeState, StateComponent,
};
use crate::core::logging::polled_in_a_project_log_route_entry;
use crate::core::nodes::NodeState;
use crate::core::pubsub::{Event, EventListener, RuntimeEvent};

use crate::core::runtime::RuntimeStatus;

/// Listener, subscribed to one stream's topic, that compiles that stream's graph when it changes,
/// and makes a failed node of it anew in place: at once when an input of it changes, and after a
/// wait, doubling with each failure, when its cause lies outside the graph.
pub(crate) struct GraphChangeListener {
    status: Arc<Mutex<RuntimeStatus>>,
    runtime_context: Arc<Mutex<Option<Arc<RuntimeContext>>>>,
    compiler: Arc<Compiler>,
}

impl GraphChangeListener {
    pub(crate) fn new(
        status: Arc<Mutex<RuntimeStatus>>,
        runtime_context: Arc<Mutex<Option<Arc<RuntimeContext>>>>,
        compiler: Arc<Compiler>,
    ) -> Self {
        Self {
            status,
            runtime_context,
            compiler,
        }
    }
}

impl GraphChangeListener {
    /// Compile the stream's graph on the async runtime, once the stream is started.
    fn commit_the_graph_once_started(&self) {
        commit_the_graph_once_started(&self.status, &self.runtime_context, &self.compiler);
    }

    /// Make the node `node_run_id` anew once its cause may have passed, when it failed for a
    /// cause the runtime retries: after the wait its failures so far earn, unless it was made
    /// anew or failed again meanwhile.
    fn make_anew_after_a_wait_when_the_runtime_retries(&self, node_run_id: &NodeRunId) {
        let Some(state) = self
            .compiler
            .scope_reading(|graph| the_state_of_the_node(graph, node_run_id))
        else {
            return;
        };
        let Some(failure) = state.failure() else {
            return;
        };
        if !failure.cause.is_retried_by_the_runtime() {
            return;
        }
        let Some(runtime_context) = self.runtime_context.lock().clone() else {
            return;
        };
        let failures_when_planned = state.failures_so_far();
        let wait = state.take_the_wait_before_the_runtime_makes_it_anew();
        tracing::info!(
            "[{node_run_id}] failed for a cause outside the graph ({:?}); the runtime makes it \
             anew in {wait:?}",
            failure.cause
        );
        let node_run_id = node_run_id.clone();
        let status = Arc::clone(&self.status);
        let runtime_context_slot = Arc::clone(&self.runtime_context);
        let compiler = Arc::clone(&self.compiler);
        runtime_context.tokio_handle().spawn(async move {
            tokio::time::sleep(wait).await;
            let still_the_same_failure = state.current() == NodeState::Error
                && state.failures_so_far() == failures_when_planned;
            if !still_the_same_failure {
                return;
            }
            log_that_the_failed_node_is_made_anew(&compiler, &node_run_id);
            commit_the_graph_once_started(&status, &runtime_context_slot, &compiler);
        });
    }

    /// Make the node `node` anew at once when it failed for a cause an edit makes anew, since an
    /// input of it changed.
    fn make_anew_when_failed(&self, node: uuid::Uuid) {
        let failed = self.compiler.scope_reading(|graph| {
            let node_run_id = graph.node_by_uuid(node)?.id.clone();
            let state = the_state_of_the_node(graph, &node_run_id)?;
            let made_anew_by_an_edit = state.current() == NodeState::Error
                && state
                    .failure()
                    .is_some_and(|failure| failure.cause.is_made_anew_by_an_edit());
            made_anew_by_an_edit.then_some(node_run_id)
        });
        let Some(node_run_id) = failed else {
            return;
        };
        tracing::info!("[{node_run_id}] an input of the failed node changed; it is made anew");
        log_that_the_failed_node_is_made_anew(&self.compiler, &node_run_id);
        self.commit_the_graph_once_started();
    }
}

/// The state of the node `node_run_id` of `graph`, while the graph holds it.
fn the_state_of_the_node(
    graph: &Graph,
    node_run_id: &NodeRunId,
) -> Option<Arc<ObservableNodeState>> {
    graph
        .traversal()
        .v(node_run_id)
        .first()?
        .get::<StateComponent>()
        .map(StateComponent::clone_inner)
}

/// Log that the next commit makes the failed node `node_run_id` anew in place.
fn log_that_the_failed_node_is_made_anew(compiler: &Compiler, node_run_id: &NodeRunId) {
    compiler.scope(|_graph, tx| {
        tx.log(PendingOperation::MakeAFailedNodeAnew(node_run_id.clone()));
    });
}

/// Compile the stream's graph `compiler` holds on the async runtime, once the stream is started.
fn commit_the_graph_once_started(
    status: &Mutex<RuntimeStatus>,
    runtime_context: &Mutex<Option<Arc<RuntimeContext>>>,
    compiler: &Arc<Compiler>,
) {
    if *status.lock() != RuntimeStatus::Started {
        tracing::debug!("[GraphChangeListener] Runtime not started, commit deferred to start()");
        return;
    }
    let Some(runtime_context) = runtime_context.lock().clone() else {
        tracing::debug!("[GraphChangeListener] No runtime context, skipping commit");
        return;
    };
    let compiler = Arc::clone(compiler);
    let runtime_context_for_the_commit = Arc::clone(&runtime_context);
    runtime_context
        .tokio_handle()
        .spawn(polled_in_a_project_log_route_entry(
            Arc::clone(runtime_context.this_streams_log_route()),
            async move {
                if let Err(e) = compiler.commit(&runtime_context_for_the_commit) {
                    tracing::error!("[GraphChangeListener] Commit failed: {}", e);
                }
            },
        ));
}

impl EventListener for GraphChangeListener {
    fn on_event(&mut self, event: &Event) -> Result<()> {
        let Event::OfALoadedStream { event, .. } = event else {
            return Ok(());
        };
        match event {
            RuntimeEvent::GraphDidChange => self.commit_the_graph_once_started(),
            RuntimeEvent::NodeStateDidChange {
                node_run_id,
                new_state: NodeState::Error,
                ..
            } => self.make_anew_after_a_wait_when_the_runtime_retries(node_run_id),
            RuntimeEvent::InputValueDidChange { node, .. } => self.make_anew_when_failed(*node),
            _ => {}
        }
        Ok(())
    }

    /// A lost event may have been a `GraphDidChange`, so the graph is compiled as if it was.
    fn on_events_lost(&mut self, _lost_event_count: u64) -> Result<()> {
        self.commit_the_graph_once_started();
        Ok(())
    }
}
