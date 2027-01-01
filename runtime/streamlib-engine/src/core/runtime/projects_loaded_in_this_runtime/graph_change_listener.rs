// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::compiler::Compiler;
use crate::core::context::RuntimeContext;
use crate::core::error::Result;
use crate::core::graph::{
    Graph, GraphNodeWithComponents, NodeRunId, ObservableNodeState, StateComponent,
};
use crate::core::nodes::NodeState;
use crate::core::pubsub::{Event, EventListener, RuntimeEvent};

use crate::core::runtime::RuntimeStatus;

/// Listener, subscribed to one comp's topic, that compiles that comp's graph when it changes,
/// and makes a failed node of it anew in place: at once when an input of it changes, and after a
/// wait, doubling with each failure, when its cause lies outside the graph, or once, as soon as
/// the nodes one edit removes left, when it was built beside them by that edit.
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
    /// Compile the project's graph off this thread, once the project is started.
    fn commit_the_graph_once_started(&self) {
        commit_the_graph_once_started(&self.status, &self.runtime_context, &self.compiler);
    }

    /// Make the node `node_run_id` anew once its cause may have passed, when it failed for a
    /// cause the runtime retries while the project is started: after the wait its failures so far
    /// earn, unless it was made anew meanwhile. One that failed beside a node leaving is made anew
    /// whatever its cause, once, as soon as that one left.
    fn make_anew_after_a_wait_when_the_runtime_retries(&self, node_run_id: &NodeRunId) {
        let Some(state) = self
            .compiler
            .scope_reading(|graph| the_state_of_the_node(graph, node_run_id))
        else {
            return;
        };
        let Some(cause) = state.failure_cause() else {
            return;
        };
        if *self.status.lock() != RuntimeStatus::Started {
            return;
        }
        // The commit waits for the one under way, which ends once the nodes it removes left.
        if state.take_the_retry_a_node_leaving_beside_it_earns() {
            tracing::info!(
                "[{node_run_id}] failed while a node the same edit removes still stopped \
                 ({cause:?}); it is made anew once that one left"
            );
            self.compiler
                .log_that_each_failed_node_is_made_anew([node_run_id]);
            self.commit_the_graph_once_started();
            return;
        }
        if !cause.is_retried_by_the_runtime() {
            return;
        }
        let Some(runtime_context) = self.runtime_context.lock().clone() else {
            return;
        };
        let made_anew_when_planned = state.made_anew_so_far();
        let wait = state.take_the_wait_before_the_runtime_makes_it_anew();
        tracing::info!(
            "[{node_run_id}] failed for a cause outside the graph ({:?}); the runtime makes it \
             anew in {wait:?}",
            cause
        );
        let node_run_id = node_run_id.clone();
        let status = Arc::clone(&self.status);
        let runtime_context_slot = Arc::clone(&self.runtime_context);
        let compiler = Arc::clone(&self.compiler);
        runtime_context.tokio_handle().spawn(async move {
            tokio::time::sleep(wait).await;
            // Off the async runtime too, as it waits for the graph's lock.
            tokio::task::spawn_blocking(move || {
                let still_the_same_failure = state.current() == NodeState::Error
                    && state.made_anew_so_far() == made_anew_when_planned;
                if !still_the_same_failure || *status.lock() != RuntimeStatus::Started {
                    return;
                }
                compiler.log_that_each_failed_node_is_made_anew([&node_run_id]);
                commit_the_graph_once_started(&status, &runtime_context_slot, &compiler);
            });
        });
    }

    /// Make the node `node` anew at once when it failed for a cause an edit makes anew, since an
    /// input of it changed.
    fn make_anew_when_failed(&self, node: uuid::Uuid) {
        let failed = self.compiler.scope_reading(|graph| {
            let node_run_id = graph.node_by_uuid(node)?.id.clone();
            let state = the_state_of_the_node(graph, &node_run_id)?;
            state
                .is_failed_for_a_cause_an_edit_makes_anew()
                .then_some(node_run_id)
        });
        let Some(node_run_id) = failed else {
            return;
        };
        tracing::info!("[{node_run_id}] an input of the failed node changed; it is made anew");
        self.compiler
            .log_that_each_failed_node_is_made_anew([&node_run_id]);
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

/// Compile the project's graph `compiler` holds on one of the async runtime's blocking threads,
/// once the project is started.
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
    let log_route = Arc::clone(runtime_context.this_projects_log_route());
    runtime_context.tokio_handle().spawn_blocking(move || {
        let _entered_this_projects_log_route = log_route.enter_on_this_thread();
        if let Err(e) = compiler.commit(&runtime_context_for_the_commit) {
            tracing::error!("[GraphChangeListener] Commit failed: {}", e);
        }
    });
}

impl EventListener for GraphChangeListener {
    fn on_event(&mut self, event: &Event) -> Result<()> {
        let Event::OfALoadedProject { event, .. } = event else {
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

    /// A lost event may have been a `GraphDidChange`, so the graph is compiled as if it was, or
    /// a node's failure, so each failed node the runtime retries is planned again; a retry
    /// planned twice makes it anew once, as the later finds it made anew.
    fn on_events_lost(&mut self, _lost_event_count: u64) -> Result<()> {
        let failed_nodes: Vec<NodeRunId> = self.compiler.scope_reading(|graph| {
            graph
                .traversal()
                .v(())
                .iter()
                .filter(|node| {
                    node.get::<StateComponent>()
                        .is_some_and(|state| state.clone_inner().current() == NodeState::Error)
                })
                .map(|node| node.id.clone())
                .collect()
        });
        for node_run_id in &failed_nodes {
            self.make_anew_after_a_wait_when_the_runtime_retries(node_run_id);
        }
        self.commit_the_graph_once_started();
        Ok(())
    }
}
