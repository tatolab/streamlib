// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use streamlib_project_repository::CompDocumentsAnEditStaged;

use std::path::{Path, PathBuf};

use super::LoadedProjectInThisRuntime;
use super::RuntimeStatus;
use super::node_interpreters::node_interpreter_launch_record::NodeInterpreterLaunchRecordOfOneProject;
use super::operations::{
    BoxFuture, GraphEditBatch, NodeInTheGraph, RuntimeOperations, WhatALiveConnectMakesOfALink,
};
use super::runtime::TokioRuntimeVariant;
use crate::core::RuntimeContext;
use crate::core::compiler::{Compiler, CompilerTransactionHandle, PendingOperation};
use crate::core::descriptors::{NodeClassImportPath, PinGroupDescriptor};
use crate::core::graph::graph_snapshot::NodeChangeADrawnLinkBlocks;
use crate::core::graph::input_values::{
    InputValueNotSetLive, InputValueToSetLive, InputValuesSetLive, LiveInputValueSetRefusal,
};
use crate::core::graph::{
    ALinkConnected, Graph, GraphEdgeWithComponents, GraphNodeWithComponents, LinkUniqueId,
    NodeRunId, PendingDeletionComponent, StateComponent, WhyTheNodeLeaves, node_named_or_refused,
};
use crate::core::logging::{
    carrying_this_threads_project_log_route_entry, polled_in_a_project_log_route_entry,
};
use crate::core::nodes::{NodeSpec, NodeState};
use crate::core::pubsub::{LoadedProjectIdentity, RuntimeEvent};
use crate::core::{Error, InputLinkPortRef, OutputLinkPortRef, Result};

mod graph_edits_in_one_commit;
mod live_graph_change_committed;
#[cfg(test)]
mod live_graph_change_committed_tests;
use live_graph_change_committed::{
    commit_live_graph_change, commit_the_graph_edits_held_for_one_commit,
    tell_the_reactive_nodes_their_beat_inbound_links_after_a_take_back,
};
mod link_disconnected;
pub(in crate::core::runtime) use link_disconnected::disconnect_impl;
mod input_value_changes_a_connect_waits_for;
pub(super) use input_value_changes_a_connect_waits_for::InputValueChangesAConnectWaitsFor;
mod link_connected_between_two_ports;
mod link_ends_this_graph_cannot_take;
mod reactive_reader_rule_of_an_edit;
pub(super) use graph_edits_in_one_commit::{ALifecycleChange, GraphEditsHeldForOneCommit};
pub(super) use link_connected_between_two_ports::{
    ALinkConnectedOrSetAside, ALinkEndTheGraphHolds, ANodeTypesPortToJudge,
    WhenTheEngineCannotWireALink, connect_impl, refuse_a_held_link_the_engine_cannot_wire,
    the_verdict_connect_takes_on_a_link, the_verdicts_connect_takes_on_links_with_node_types_ports,
    what_a_connect_makes_of_each_link_at_a_placed_level,
};
#[cfg(test)]
use reactive_reader_rule_of_an_edit::refuse_a_removal_that_strands_a_reactive_reader;
use reactive_reader_rule_of_an_edit::{ARemoval, the_reader_rule_is_left_to_the_close};

// =============================================================================
// Core Implementation Functions ('static async fns for spawn compatibility)
// =============================================================================

type LiveCommitContext = Option<Arc<RuntimeContext>>;

/// What every graph change on one comp works through: the comp's
/// compiler, the context it compiles against right away, if any, the
/// project whose topic it publishes on, and the input value changes a
/// connect waits for while it makes its link.
pub(super) struct LiveGraphChangeOnOneComp {
    compiler: Arc<Compiler>,
    live: LiveCommitContext,
    project: LoadedProjectIdentity,
    /// The graph edits held for one commit this change joins, which keep its events until
    /// they close.
    held_for_one_commit: Option<Arc<GraphEditsHeldForOneCommit>>,
    one_input_value_change_at_a_time: InputValueChangesAConnectWaitsFor,
}

/// Announce `event`, which names `of_the_link` when it is about one, on `project`'s topic, or
/// keep it with `held_for_one_commit` until those edits close.
fn announce_or_hold(
    project: &LoadedProjectIdentity,
    held_for_one_commit: Option<&GraphEditsHeldForOneCommit>,
    of_the_link: Option<&LinkUniqueId>,
    event: RuntimeEvent,
) {
    match held_for_one_commit {
        Some(held) => held.hold_the_event(of_the_link, event),
        None => project.publish_on_this_projects_topic(event),
    }
}

thread_local! {
    static IS_A_NODE_EXECUTION_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn mark_this_thread_as_a_node_execution_thread() {
    IS_A_NODE_EXECUTION_THREAD.with(|marker| marker.set(true));
}

fn this_thread_may_commit_inline() -> bool {
    !IS_A_NODE_EXECUTION_THREAD.with(|marker| marker.get())
}

/// Whether an added node's config references are checked against the graph it joins.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ConfigReferencesOfTheAddedNode {
    /// A live add: every node a reference names must already be in the graph.
    CheckedAgainstTheGraphItJoins,
    /// A graph load: the whole graph was validated before its first node was
    /// added, so a reference may name a node listed after it.
    ValidatedWithTheWholeGraphBeforeTheAdd,
}

fn a_load_holds_the_type_as_a_placeholder(
    node_interpreter_launch_record: &NodeInterpreterLaunchRecordOfOneProject,
    node_type: &NodeClassImportPath,
    config_references_of_the_added_node: ConfigReferencesOfTheAddedNode,
) -> bool {
    config_references_of_the_added_node
        == ConfigReferencesOfTheAddedNode::ValidatedWithTheWholeGraphBeforeTheAdd
        && node_interpreter_launch_record
            .node_types_this_project_resolves()
            .placeholder_of_the_node_type_not_described(node_type)
            .is_some()
}

/// Describe `node_type` in the project's own interpreter when the project does not resolve it
/// yet, off the async worker, since a describe runs for as long as the module's import does;
/// a type a load holds as a placeholder is not described. Once the type is described a later
/// call does nothing, so an add that splits a node's input values by its type describes it
/// first, and the add itself describes nothing again.
pub(super) async fn describe_the_type_an_add_names_when_it_must(
    node_interpreter_launch_record: &Arc<NodeInterpreterLaunchRecordOfOneProject>,
    node_type: &NodeClassImportPath,
    lend_directory: Option<PathBuf>,
    config_references_of_the_added_node: ConfigReferencesOfTheAddedNode,
) -> Result<()> {
    if a_load_holds_the_type_as_a_placeholder(
        node_interpreter_launch_record,
        node_type,
        config_references_of_the_added_node,
    ) || !node_interpreter_launch_record.a_live_add_must_describe(node_type)
    {
        return Ok(());
    }
    let node_type = node_type.clone();
    let launch_record = Arc::clone(node_interpreter_launch_record);
    tokio::task::spawn_blocking(carrying_this_threads_project_log_route_entry(move || {
        launch_record
            .describe_and_register_a_type_a_live_add_names(&node_type, lend_directory.as_deref())
    }))
    .await
    .map_err(|join_failure| {
        Error::Runtime(format!(
            "the describe of a node type did not finish: {join_failure}"
        ))
    })?
}

pub(super) async fn add_node_impl(
    live_graph_change: LiveGraphChangeOnOneComp,
    node_interpreter_launch_record: Arc<NodeInterpreterLaunchRecordOfOneProject>,
    lend_directory: Option<PathBuf>,
    spec: NodeSpec,
    config_references_of_the_added_node: ConfigReferencesOfTheAddedNode,
) -> Result<NodeInTheGraph> {
    let LiveGraphChangeOnOneComp {
        compiler,
        live,
        project,
        held_for_one_commit,
        ..
    } = live_graph_change;
    let emit_will_add = |id: &NodeRunId| {
        announce_or_hold(
            &project,
            held_for_one_commit.as_deref(),
            None,
            RuntimeEvent::RuntimeWillAddNode {
                node_run_id: id.clone(),
            },
        );
    };

    let emit_did_add = |id: &NodeRunId| {
        announce_or_hold(
            &project,
            held_for_one_commit.as_deref(),
            None,
            RuntimeEvent::RuntimeDidAddNode {
                node_run_id: id.clone(),
            },
        );
    };

    let a_load_holds_its_type_as_a_placeholder = a_load_holds_the_type_as_a_placeholder(
        &node_interpreter_launch_record,
        &spec.name,
        config_references_of_the_added_node,
    );
    describe_the_type_an_add_names_when_it_must(
        &node_interpreter_launch_record,
        &spec.name,
        lend_directory,
        config_references_of_the_added_node,
    )
    .await?;

    let ident_for_err = spec.name.clone();

    let added = compiler.scope(|graph, tx| -> Result<NodeInTheGraph> {
        let (node_id, assigned_display_name) = graph
            .traversal_mut()
            .add_v(spec)?
            .first()
            .map(|node| (node.id.clone(), node.display_name.clone()))
            .ok_or_else(|| Error::GraphError("Could not create node".into()))?;

        // Registry miss: `add_v` already attached `StateComponent(Error)` so
        // the failed node is visible to `graph`. Skip pending-op
        // logging so the compiler doesn't try to spawn it. Emit the
        // graph-changed events so subscribers see the new node, then surface
        // the typed error.
        let registry_miss = graph
            .traversal()
            .v(&node_id)
            .first()
            .and_then(|node| node.get::<StateComponent>())
            .map(|state_component| state_component.current() == NodeState::Error)
            .unwrap_or(false);

        if registry_miss {
            emit_will_add(&node_id);
            emit_did_add(&node_id);
            if a_load_holds_its_type_as_a_placeholder {
                return Ok(NodeInTheGraph {
                    node_run_id: node_id,
                    name: assigned_display_name,
                });
            }
            return Err(Error::UnknownNodeType {
                ident: ident_for_err,
            });
        }

        if config_references_of_the_added_node
            == ConfigReferencesOfTheAddedNode::CheckedAgainstTheGraphItJoins
        {
            let Some(input_values_of_the_added_node) = graph
                .traversal()
                .v(&node_id)
                .first()
                .map(|node| node.input_values.clone())
            else {
                return Err(Error::GraphError("Could not create node".into()));
            };
            let node_types = node_interpreter_launch_record.node_types_this_project_resolves();
            if let Err(refusal) =
                crate::core::graph::refuse_input_values_naming_a_node_the_graph_does_not_hold(
                    graph,
                    node_types,
                    &node_id,
                    &input_values_of_the_added_node,
                )
            {
                if !graph.drop_the_node(&node_id, WhyTheNodeLeaves::Removed) {
                    tracing::warn!("`{node_id}`, whose add was refused, was not dropped");
                }
                return Err(refusal);
            }
        }

        emit_will_add(&node_id);
        tx.log(PendingOperation::AddNode(node_id.clone()));
        emit_did_add(&node_id);
        Ok(NodeInTheGraph {
            node_run_id: node_id,
            name: assigned_display_name,
        })
    })?;

    commit_live_graph_change(&compiler, live).await?;

    announce_or_hold(
        &project,
        held_for_one_commit.as_deref(),
        None,
        RuntimeEvent::GraphDidChange,
    );

    Ok(added)
}

pub(in crate::core::runtime) fn mark_the_node_and_each_of_its_links_pending_deletion(
    graph: &mut Graph,
    tx: &CompilerTransactionHandle,
    node_run_id: &NodeRunId,
) -> Result<()> {
    if !graph.traversal().v(node_run_id).exists() {
        return Err(Error::NodeNotFound(node_run_id.to_string()));
    }
    let inbound_links: Vec<LinkUniqueId> = graph
        .traversal_mut()
        .v(node_run_id)
        .in_e()
        .iter()
        .map(|link| link.id.clone())
        .collect();
    let outbound_links: Vec<LinkUniqueId> = graph
        .traversal_mut()
        .v(node_run_id)
        .out_e()
        .iter()
        .map(|link| link.id.clone())
        .collect();
    for link_id in inbound_links.into_iter().chain(outbound_links) {
        if let Some(link) = graph.traversal_mut().e(&link_id).first_mut() {
            link.insert(PendingDeletionComponent);
        }
        tx.log(PendingOperation::RemoveLink(link_id));
    }
    if let Some(node) = graph.traversal_mut().v(node_run_id).first_mut() {
        node.insert(PendingDeletionComponent);
    }
    tx.log(PendingOperation::RemoveNode(
        node_run_id.clone(),
        WhyTheNodeLeaves::Removed,
    ));
    Ok(())
}

pub(super) async fn remove_node_impl(
    live_graph_change: LiveGraphChangeOnOneComp,
    node_run_id: NodeRunId,
) -> Result<()> {
    let LiveGraphChangeOnOneComp {
        compiler,
        live,
        project,
        held_for_one_commit,
        ..
    } = live_graph_change;
    compiler.scope(|graph, tx| {
        mark_the_node_and_each_of_its_links_pending_deletion(graph, tx, &node_run_id)
    })?;

    let removal_outcome = commit_live_graph_change(&compiler, live).await;
    if removal_outcome.is_err()
        && compiler.scope(|graph, _tx| graph.traversal().v(&node_run_id).exists())
    {
        return removal_outcome;
    }

    for event in [
        RuntimeEvent::RuntimeWillRemoveNode {
            node_run_id: node_run_id.clone(),
        },
        RuntimeEvent::RuntimeDidRemoveNode {
            node_run_id: node_run_id.clone(),
        },
        RuntimeEvent::GraphDidChange,
    ] {
        announce_or_hold(&project, held_for_one_commit.as_deref(), None, event);
    }

    removal_outcome
}

/// The node `node_name` names once cast in the project `project_id`, whose
/// graph `compiler` holds.
///
/// Refused by name when the project holds no node by that name, listing the
/// ones it does.
fn the_node_this_comp_names(
    compiler: &Arc<Compiler>,
    project_id: &str,
    node_name: &str,
) -> Result<NodeInTheGraph> {
    compiler.scope(|graph, _tx| {
        node_named_or_refused(graph, project_id, node_name).map(|named| NodeInTheGraph {
            node_run_id: named.id.clone(),
            name: named.display_name.clone(),
        })
    })
}

impl LoadedProjectInThisRuntime {
    fn live_commit_context(&self) -> LiveCommitContext {
        if !this_thread_may_commit_inline() {
            return None;
        }
        if *self.status.lock() != RuntimeStatus::Started {
            return None;
        }
        self.runtime_context.lock().clone()
    }

    /// A graph change on this comp, compiled right away when it may be, or joined to the
    /// graph edits the running task holds for one commit.
    pub(super) fn live_graph_change(&self) -> LiveGraphChangeOnOneComp {
        LiveGraphChangeOnOneComp {
            compiler: Arc::clone(&self.compiler),
            live: self.live_commit_context(),
            project: self.loaded_project_identity().clone(),
            held_for_one_commit: GraphEditsHeldForOneCommit::the_ones_this_task_holds(),
            one_input_value_change_at_a_time: InputValueChangesAConnectWaitsFor::TheProjectsOne(
                Arc::clone(&self.one_input_value_change_at_a_time),
            ),
        }
    }

    fn tokio_runtime_variant(&self) -> &TokioRuntimeVariant {
        &self
            .engine_resources_shared_by_every_project()
            .tokio_runtime_variant
    }

    pub(super) fn lend_directory(&self) -> Option<PathBuf> {
        self.engine_resources_shared_by_every_project()
            .node_interpreter_lend_directory
            .get()
            .map(Path::to_path_buf)
    }

    /// `operation`, polled with this project's log route entered wherever it
    /// runs.
    fn in_this_projects_log_route<'operation, T>(
        &self,
        operation: impl std::future::Future<Output = Result<T>> + Send + 'operation,
    ) -> BoxFuture<'operation, Result<T>> {
        Box::pin(polled_in_a_project_log_route_entry(
            Arc::clone(self.log_route()),
            operation,
        ))
    }

    /// Run `operation` to completion from synchronous code, whichever tokio
    /// runtime the engine runs on, with this project's log route entered.
    pub(super) fn block_on_the_engines_tokio_runtime<T: Send + 'static>(
        &self,
        operation: impl std::future::Future<Output = Result<T>> + Send + 'static,
    ) -> Result<T> {
        let operation = self.in_this_projects_log_route(operation);
        match self.tokio_runtime_variant() {
            TokioRuntimeVariant::TokioRuntimeTheRunnerOwns(handle) => handle.block_on(operation),
            TokioRuntimeVariant::ExternalTokioHandle(handle) => {
                let (tx, rx) = std::sync::mpsc::channel();
                handle.spawn(async move {
                    let _ = tx.send(operation.await);
                });
                rx.recv()
                    .map_err(|_| Error::Runtime("Task channel closed".into()))?
            }
        }
    }

    pub fn add_node_reporting_its_name(&self, spec: NodeSpec) -> Result<NodeInTheGraph> {
        let node_interpreter_launch_record = Arc::clone(&self.node_interpreter_launch_record);
        let lend_directory = self.lend_directory();
        self.in_one_commit_from_synchronous_code(move |change| {
            add_node_impl(
                change,
                node_interpreter_launch_record,
                lend_directory,
                spec,
                ConfigReferencesOfTheAddedNode::CheckedAgainstTheGraphItJoins,
            )
        })
    }

    /// Add one node of a graph load whose references were validated with the
    /// whole graph, so a reference may name a node the load adds later.
    pub(crate) fn add_node_of_a_validated_graph_load(
        &self,
        spec: NodeSpec,
    ) -> Result<NodeInTheGraph> {
        self.block_on_the_engines_tokio_runtime(add_node_impl(
            self.live_graph_change(),
            Arc::clone(&self.node_interpreter_launch_record),
            self.lend_directory(),
            spec,
            ConfigReferencesOfTheAddedNode::ValidatedWithTheWholeGraphBeforeTheAdd,
        ))
    }
}

// =============================================================================
// RuntimeOperations Implementation
// =============================================================================

impl RuntimeOperations for LoadedProjectInThisRuntime {
    fn add_node_async(&self, spec: NodeSpec) -> BoxFuture<'_, Result<NodeInTheGraph>> {
        self.in_this_projects_log_route(self.in_one_commit(async move {
            add_node_impl(
                self.live_graph_change(),
                Arc::clone(&self.node_interpreter_launch_record),
                self.lend_directory(),
                spec,
                ConfigReferencesOfTheAddedNode::CheckedAgainstTheGraphItJoins,
            )
            .await
        }))
    }

    fn the_node_named(&self, node_name: &str) -> Result<NodeInTheGraph> {
        the_node_this_comp_names(&self.compiler, self.project_id(), node_name)
    }

    fn remove_node_async(&self, node_run_id: NodeRunId) -> BoxFuture<'_, Result<()>> {
        // Judged holding the project's one writer, so the graph and the links drawn it judges
        // are the ones the removal is made on.
        let joined = the_reader_rule_is_left_to_the_close();
        self.in_this_projects_log_route(self.in_one_commit(async move {
            self.refuse_a_node_change_a_drawn_link_names(
                &node_run_id,
                NodeChangeADrawnLinkBlocks::Removal,
            )?;
            if !joined {
                self.refuse_a_removal_this_project_cannot_take(ARemoval::OfANode(&node_run_id))?;
            }
            remove_node_impl(self.live_graph_change(), node_run_id).await
        }))
    }

    fn connect_async(
        &self,
        from: OutputLinkPortRef,
        to: InputLinkPortRef,
    ) -> BoxFuture<'_, Result<LinkUniqueId>> {
        let when_the_engine_cannot_wire_it = self.the_connect_an_edit_makes();
        self.in_this_projects_log_route(self.in_one_commit(async move {
            connect_impl(
                self.live_graph_change(),
                from,
                to,
                ALinkConnected::MadeNow,
                when_the_engine_cannot_wire_it,
            )
            .await?
            .connected()
        }))
    }

    fn disconnect_async(&self, link_id: LinkUniqueId) -> BoxFuture<'_, Result<()>> {
        let joined = the_reader_rule_is_left_to_the_close();
        self.in_this_projects_log_route(self.in_one_commit(async move {
            if !joined {
                self.refuse_a_removal_this_project_cannot_take(ARemoval::OfALink(&link_id))?;
            }
            disconnect_impl(self.live_graph_change(), link_id).await
        }))
    }

    fn apply_a_comp_graph_operation_live(
        &self,
        graph_operation: streamlib_project_repository::CompGraphOperation,
    ) -> BoxFuture<'_, Result<streamlib_project_repository::CompGraphOperation>> {
        self.in_this_projects_log_route(
            self.apply_a_comp_graph_operation_to_the_live_graph(graph_operation),
        )
    }

    fn what_a_live_connect_makes_of_the_link(
        &self,
        link: &streamlib_project_repository::CompGraphDocumentLink,
    ) -> Result<WhatALiveConnectMakesOfALink> {
        self.what_a_connect_makes_of_the_link(link)
    }

    fn the_verdict_of_a_link_between_two_running_nodes(
        &self,
        link: &streamlib_project_repository::CompGraphDocumentLink,
    ) -> Option<crate::core::descriptors::PinLinkVerdict> {
        self.the_verdict_of_a_link_between_two_running_nodes(link)
    }

    fn the_verdict_of_a_link_between_two_node_types(
        &self,
        from: crate::core::runtime::PortOfANodeOfAType<'_>,
        to: crate::core::runtime::PortOfANodeOfAType<'_>,
    ) -> Option<crate::core::descriptors::PinLinkVerdict> {
        self.the_verdict_of_a_link_between_two_node_types(from, to)
    }

    fn what_a_live_connect_makes_of_links_with_node_types_ports<'a>(
        &'a self,
        held: &'a streamlib_project_repository::CompGraphDocumentLinkEnd,
        held_direction: crate::core::PortDirection,
        node_types_ports: &'a [crate::core::runtime::ANodeTypesPort<'a>],
    ) -> BoxFuture<'a, Result<Vec<Result<WhatALiveConnectMakesOfALink>>>> {
        self.in_this_projects_log_route(async move {
            self.what_a_connect_makes_of_links_with_node_types_ports(
                held,
                held_direction,
                node_types_ports,
            )
        })
    }

    fn what_a_connect_makes_of_each_link_at_a_placed_level(
        &self,
        level: &streamlib_project_repository::CompGraphDocument,
        links: &[streamlib_project_repository::CompGraphDocumentLink],
    ) -> Vec<Result<WhatALiveConnectMakesOfALink>> {
        what_a_connect_makes_of_each_link_at_a_placed_level(
            self.node_types_this_project_resolves(),
            level,
            links,
        )
    }

    fn the_live_graph_takes_the_operation_only_as_drawn(
        &self,
        graph_operation: &streamlib_project_repository::CompGraphOperation,
    ) -> bool {
        self.the_operation_is_drawn_before_the_live_graph_takes_it(graph_operation)
    }

    fn the_name_a_node_added_with_none_takes(
        &self,
        node_type: &str,
        names_at_the_level: &std::collections::HashSet<String>,
    ) -> Result<String> {
        self.the_name_a_node_of_the_type_takes_at_a_level(node_type, names_at_the_level)
    }

    fn the_ports_a_node_type_declares(
        &self,
        node_type: &str,
    ) -> Option<crate::core::GraphNodePorts> {
        self.node_types_this_project_resolves()
            .port_info(&NodeClassImportPath::new(node_type).ok()?)
    }

    fn the_pin_groups_a_node_type_declares(&self, node_type: &str) -> Vec<PinGroupDescriptor> {
        self.node_types_this_project_resolves()
            .the_pin_groups_of(node_type)
    }

    fn refuse_an_input_value_its_input_does_not_take(
        &self,
        node_type: &NodeClassImportPath,
        node_name: &str,
        input_values_after_the_set: &serde_json::Map<String, serde_json::Value>,
        input: &str,
        member: Option<&str>,
        value: Option<&serde_json::Value>,
    ) -> std::result::Result<(), crate::core::graph::input_values::InputValueRefusal> {
        crate::core::nodes::refuse_a_saved_value_on_the_input_of_an_output_a_panel_writes(
            self.node_types_this_project_resolves(),
            node_type,
            node_name,
            input,
            value,
        )?;
        let node = crate::core::graph::input_values::NodeAnInputValueIsSetOn {
            name: node_name,
            node_type,
            input_values_after_the_set,
        };
        crate::core::graph::input_values::refuse_an_input_value_its_input_does_not_take(
            self.node_types_this_project_resolves(),
            &node,
            input,
            member,
            value,
        )
    }

    fn set_input_values_live(
        &self,
        sets: &[InputValueToSetLive],
    ) -> std::result::Result<InputValuesSetLive, LiveInputValueSetRefusal> {
        LoadedProjectInThisRuntime::set_input_values_live(self, sets)
    }

    fn move_input_values_live(
        &self,
        sets: &[InputValueToSetLive],
        over: std::time::Duration,
    ) -> std::result::Result<Vec<InputValueNotSetLive>, LiveInputValueSetRefusal> {
        LoadedProjectInThisRuntime::move_input_values_live(self, sets, over)
    }

    fn the_value_an_input_reads_now(
        &self,
        node: uuid::Uuid,
        input: &str,
        member: Option<&str>,
    ) -> Option<serde_json::Value> {
        LoadedProjectInThisRuntime::the_value_an_input_reads_now(self, node, input, member)
    }

    fn edit_the_contents_of_a_running_node(
        &self,
        node: uuid::Uuid,
        edit: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Map<String, serde_json::Value>> {
        LoadedProjectInThisRuntime::edit_the_contents_of_a_running_node(self, node, edit)
    }

    fn refuse_a_node_a_live_add_would_refuse(
        &self,
        node_type: &str,
        node_name: &str,
        input_values: &serde_json::Map<String, serde_json::Value>,
    ) -> BoxFuture<'_, Result<()>> {
        let launch_record = Arc::clone(&self.node_interpreter_launch_record);
        let lend_directory = self.lend_directory();
        let node_type = NodeClassImportPath::new(node_type)
            .map_err(|refusal| Error::GraphError(format!("node type `{node_type}`: {refusal}")));
        let node_name = node_name.to_owned();
        let input_values = input_values.clone();
        self.in_this_projects_log_route(async move {
            let node_type = node_type?;
            if launch_record.a_live_add_must_describe(&node_type) {
                let launch_record = Arc::clone(&launch_record);
                let described_type = node_type.clone();
                tokio::task::spawn_blocking(carrying_this_threads_project_log_route_entry(
                    move || {
                        launch_record.describe_and_register_a_type_a_live_add_names(
                            &described_type,
                            lend_directory.as_deref(),
                        )
                    },
                ))
                .await
                .map_err(|join_failure| {
                    Error::Runtime(format!(
                        "the describe of a node type did not finish: {join_failure}"
                    ))
                })??;
            }
            let node_types = launch_record.node_types_this_project_resolves();
            if node_types.port_info(&node_type).is_none() {
                return Err(Error::UnknownNodeType { ident: node_type });
            }
            node_types.refuse_a_node_this_project_cannot_add(&node_name, &node_type, &input_values)
        })
    }

    fn reconcile_each_comp_fragment_to_the_comp_it_references_live(
        &self,
    ) -> BoxFuture<'_, Result<()>> {
        self.in_this_projects_log_route(async move {
            self.reconcile_the_live_graph_to_the_comps_an_edit_staged(
                None,
                &CompDocumentsAnEditStaged::default(),
            )
            .await
        })
    }

    fn to_json_async(&self) -> BoxFuture<'_, Result<serde_json::Value>> {
        Box::pin(async move { LoadedProjectInThisRuntime::to_json(self) })
    }

    fn open_a_viewer_of_an_output_port(
        &self,
        node_id: String,
        port_name: String,
        process_id_of_the_viewer: Option<u32>,
    ) -> BoxFuture<'_, Result<crate::core::runtime::OutputPortViewerHeldOpen>> {
        self.in_this_projects_log_route(async move {
            self.open_a_viewer_of_an_output_port_holding_its_channel(
                &node_id,
                &port_name,
                process_id_of_the_viewer,
            )
            .await
        })
    }

    fn open_a_viewer_of_an_output_port_through_a_display_view(
        &self,
        node_id: String,
        port_name: String,
        process_id_of_the_viewer: Option<u32>,
        display_view: streamlib_runtime_client_contract::local_api_wire_contract::DisplayViewAViewerAsksFor,
    ) -> BoxFuture<'_, Result<crate::core::runtime::OutputPortViewerHeldOpen>> {
        self.in_this_projects_log_route(async move {
            self.open_a_viewer_through_a_display_view_holding_its_channel(
                &node_id,
                &port_name,
                process_id_of_the_viewer,
                display_view,
            )
            .await
        })
    }

    fn the_running_view_node_a_panel_writes(
        &self,
        node_id: String,
        port_name: String,
        value: serde_json::Value,
    ) -> BoxFuture<'_, Result<uuid::Uuid>> {
        self.in_this_projects_log_route(
            self.read_the_running_view_node_a_panel_writes(node_id, port_name, value),
        )
    }

    fn the_top_level_graph_input_declaring(
        &self,
        input_name: String,
        comp: Option<String>,
    ) -> BoxFuture<'_, Result<crate::core::runtime::TopLevelGraphInputDeclaringACompInput>> {
        self.in_this_projects_log_route(
            self.read_the_top_level_graph_input_declaring(input_name, comp),
        )
    }

    fn add_node(&self, spec: NodeSpec) -> Result<NodeRunId> {
        self.add_node_reporting_its_name(spec)
            .map(|added| added.node_run_id)
    }

    fn remove_node(&self, node_run_id: &NodeRunId) -> Result<()> {
        let project = self.this_project_held_for_a_task()?;
        let node_run_id = node_run_id.clone();
        let joined = the_reader_rule_is_left_to_the_close();
        // Judged holding the project's one writer, as `remove_node_async` judges it.
        self.in_one_commit_from_synchronous_code(move |change| async move {
            project.refuse_a_node_change_a_drawn_link_names(
                &node_run_id,
                NodeChangeADrawnLinkBlocks::Removal,
            )?;
            if !joined {
                project
                    .refuse_a_removal_this_project_cannot_take(ARemoval::OfANode(&node_run_id))?;
            }
            remove_node_impl(change, node_run_id).await
        })
    }

    fn connect(&self, from: OutputLinkPortRef, to: InputLinkPortRef) -> Result<LinkUniqueId> {
        let when_the_engine_cannot_wire_it = self.the_connect_an_edit_makes();
        self.in_one_commit_from_synchronous_code(move |change| async move {
            connect_impl(
                change,
                from,
                to,
                ALinkConnected::MadeNow,
                when_the_engine_cannot_wire_it,
            )
            .await?
            .connected()
        })
    }

    fn disconnect(&self, link_id: &LinkUniqueId) -> Result<()> {
        let project = self.this_project_held_for_a_task()?;
        let link_id = link_id.clone();
        let joined = the_reader_rule_is_left_to_the_close();
        self.in_one_commit_from_synchronous_code(move |change| async move {
            if !joined {
                project.refuse_a_removal_this_project_cannot_take(ARemoval::OfALink(&link_id))?;
            }
            disconnect_impl(change, link_id).await
        })
    }

    fn open_a_graph_edit_batch(self: Arc<Self>) -> Result<Box<dyn GraphEditBatch>> {
        Ok(Box::new(self.open_a_graph_edit_batch_of_this_comp()?))
    }

    fn request_this_projects_shutdown(&self, reason: &str) -> Result<()> {
        self.ask_for_this_projects_shutdown(reason);
        Ok(())
    }

    fn request_a_function_node_promotion_out_of_the_islands_of_the_reader_it_crashed(
        &self,
        function_node_id: &NodeRunId,
        reader_id: &NodeRunId,
        promotion_request_number: u64,
        reason: &str,
    ) -> Result<()> {
        self.compiler.scope(|_graph, tx| {
            tx.log(
                PendingOperation::PromoteAFunctionNodeOutOfTheIslandsOfTheReaderItCrashed {
                    function_node_id: function_node_id.clone(),
                    reader_id: reader_id.clone(),
                    promotion_request_number,
                    reason: reason.to_string(),
                },
            );
        });
        self.loaded_project_identity()
            .publish_on_this_projects_topic(RuntimeEvent::GraphDidChange);
        Ok(())
    }

    fn request_each_link_of_a_node_an_end_refused_be_wired_again(
        &self,
        node_run_id: &NodeRunId,
    ) -> Result<()> {
        if self
            .compiler
            .log_each_link_of_a_node_an_end_refused_to_wire_it_again(node_run_id)
        {
            self.loaded_project_identity()
                .publish_on_this_projects_topic(RuntimeEvent::GraphDidChange);
        }
        Ok(())
    }

    fn to_json(&self) -> Result<serde_json::Value> {
        LoadedProjectInThisRuntime::to_json(self)
    }
}

#[cfg(test)]
mod inline_commit_thread_guard_tests;

#[cfg(test)]
mod connect_wires_a_matching_link_in_silence_tests;

#[cfg(test)]
mod connect_refuses_a_link_its_pin_types_refuse_through_passers_tests;

#[cfg(test)]
mod connect_on_a_test_thread;

#[cfg(test)]
mod connect_judges_two_typed_pins_by_their_verdict_tests;

#[cfg(test)]
mod connect_refuses_an_island_into_the_app_process_tests;

#[cfg(test)]
mod connect_resolves_a_pin_type_found_another_way_tests;

#[cfg(test)]
mod connect_grows_a_pin_group_tests;

#[cfg(test)]
mod inputs_set_or_wired_while_playing_tests;
