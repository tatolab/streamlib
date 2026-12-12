// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stream's input, named by the port its top-level `GraphInput` declares: the node whose
//! `value` input a set naming no node sets.

use crate::core::graph::graph_fragment_flattening::RunningNodeOfAComp;
use uuid::Uuid;

use crate::core::descriptors::PinType;
use crate::core::error::{Error, Result, WhyANodeOfAProjectIsNotRunning};
use crate::core::graph::graph_interface_resolution::{
    GRAPH_INTERFACE_PORT_CONFIG_KEY, GRAPH_INTERFACE_VALUE_PORT_NAME,
};
use crate::core::graph::{
    Graph, GraphNode, GraphNodeWithComponents, NodeInstanceComponent, cast_exposed_name_to_url_safe,
};
use crate::core::runtime::LoadedProjectInThisRuntime;
use crate::core::runtime::projects_loaded_in_this_runtime::node_of_a_project_not_running::the_refusal_of_a_reach_for_a_node_not_running;

/// The top-level `GraphInput` declaring one of a stream's inputs.
#[derive(Debug)]
pub struct TopLevelGraphInputDeclaringAStreamInput {
    /// The `GraphInput` node, by UUID.
    pub node: Uuid,
    /// The pin type its `value` carries; `None` while neither its `pin_type` setting nor a link
    /// settles one.
    pub pin_type: Option<PinType>,
    /// Why its node does not run while its stream is not held from its document, naming the
    /// input; `None` when it runs, or the stream is held, keeping the value for its next start.
    pub refusal_while_its_node_does_not_run: Option<Error>,
}

impl LoadedProjectInThisRuntime {
    /// The top-level `GraphInput` of this stream declaring the input `input_name`, compared as
    /// every exposed name is cast: in an open project, one of the comp `comp` names by the name
    /// its root places it under. Refused for a name none declares, naming the stream's inputs.
    /// The stream's graph lock is held across a compile, so the read waits off the async workers.
    pub(crate) async fn read_the_top_level_graph_input_declaring(
        &self,
        input_name: String,
        comp: Option<String>,
    ) -> Result<TopLevelGraphInputDeclaringAStreamInput> {
        let project_id = self.project_id().to_string();
        let why_a_node_that_has_not_failed_does_not_run =
            self.why_a_node_of_this_project_that_has_not_failed_does_not_run();
        let compiler = std::sync::Arc::clone(&self.compiler);
        tokio::task::spawn_blocking(
            crate::core::logging::carrying_this_threads_project_log_route_entry(move || {
                compiler.scope_reading(|graph| {
                    let node = the_graph_input_declaring_the_input(
                        graph,
                        &project_id,
                        &input_name,
                        comp.as_deref(),
                    )?;
                    let refusal_while_its_node_does_not_run =
                        (why_a_node_that_has_not_failed_does_not_run
                            != WhyANodeOfAProjectIsNotRunning::HeldFromItsDocument
                            && node.get::<NodeInstanceComponent>().is_none())
                        .then(|| {
                            the_refusal_of_a_reach_for_a_node_not_running(
                                node,
                                why_a_node_that_has_not_failed_does_not_run,
                                format!(
                                    "`GraphInput` node `{}` of the project `{project_id}` is not \
                                 running, so the Input `{input_name}` reaches no reader yet",
                                    node.display_name
                                ),
                            )
                        });
                    Ok(TopLevelGraphInputDeclaringAStreamInput {
                        node: node.node_uuid,
                        pin_type: the_pin_type_a_graph_input_carries(node)?,
                        refusal_while_its_node_does_not_run,
                    })
                })
            }),
        )
        .await
        .map_err(|join_failure| {
            Error::Runtime(format!(
                "the read of a stream's inputs failed to join: {join_failure}"
            ))
        })?
    }
}

/// The top-level `GraphInput` of the stream `project_id` declaring the input `input_name`: in an
/// open project, one of the comp named `comp`, among the ones running at its own level.
fn the_graph_input_declaring_the_input<'graph>(
    graph: &'graph Graph,
    project_id: &str,
    input_name: &str,
    comp: Option<&str>,
) -> Result<&'graph GraphNode> {
    let input_cast = cast_exposed_name_to_url_safe(input_name)?;
    let of_the_comp = |node: &GraphNode| {
        comp.is_none_or(|comp| {
            cast_exposed_name_to_url_safe(&node.display_name).is_ok_and(|name_cast| {
                RunningNodeOfAComp::of_the_running_name_cast(
                    &name_cast,
                    &std::collections::HashSet::from([comp]),
                )
                .is_some()
            })
        })
    };
    let graph_inputs: Vec<&GraphNode> = graph
        .every_graph_input()
        .filter(|node| of_the_comp(node))
        .collect();
    let declared_port_of = |node: &GraphNode| -> Option<String> {
        node.input_values
            .get(GRAPH_INTERFACE_PORT_CONFIG_KEY)?
            .as_str()
            .map(str::to_string)
    };
    if let Some(node) = graph_inputs.iter().find(|node| {
        declared_port_of(node).is_some_and(|port| {
            cast_exposed_name_to_url_safe(&port).is_ok_and(|port_cast| port_cast == input_cast)
        })
    }) {
        return Ok(node);
    }
    let mut inputs_the_project_has: Vec<String> = graph_inputs
        .iter()
        .filter_map(|node| declared_port_of(node))
        .collect();
    inputs_the_project_has.sort();
    Err(Error::CompHasNoInputNamed {
        stream: project_id.to_string(),
        input: input_name.to_string(),
        inputs_the_project_has,
    })
}

/// The pin type the top-level `GraphInput` `node` carries, as its `value` input resolved it from
/// its settings and its links.
fn the_pin_type_a_graph_input_carries(node: &GraphNode) -> Result<Option<PinType>> {
    node.input_port(GRAPH_INTERFACE_VALUE_PORT_NAME)
        .map(|value| value.pin.as_ref().map(|pin| pin.pin_type.clone()))
        .ok_or_else(|| {
            Error::Configuration(format!(
                "`GraphInput` node `{}` has no `{GRAPH_INTERFACE_VALUE_PORT_NAME}` input",
                node.display_name
            ))
        })
}
