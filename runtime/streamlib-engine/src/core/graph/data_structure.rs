// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use crate::core::context::ProjectClockSpec;
use crate::core::nodes::NodeTypesOneProjectResolves;

use super::edges::Link;
use super::nodes::{GraphNode, NodeRunId};
use super::{GraphEdgeWithComponents, PendingDeletionComponent, PortInfo};
use petgraph::graph::DiGraph;

use super::traversal::{TraversalSource, TraversalSourceMut};
use crate::core::PortDirection;
use crate::core::compiler::compiler_ops::function_node_pool::{
    FunctionNodePoolKind, is_the_function_node_pool_type,
};
use crate::core::compiler::compiler_ops::input_port_pin_values::the_inputs_a_function_node_has_no_value_for;
use crate::core::graph::display_view_of_a_viewer::is_a_node_type_the_runtime_runs_for_itself;
use crate::core::graph::input_values::{
    LiveInputValuesOfAProject, ValuesWiresCarryIntoSettings, the_value_an_input_reads,
};
use crate::core::graph::pin_type_link_checks::the_verdict_on_a_link_between_typed_ends;
use crate::core::graph::the_pin_a_port_resolves_to;
use crate::core::graph::{LinkAsGiven, MessagesOfEachLinkOfAGraph};
use crate::core::json_schema::{
    GraphNodeOutput, GraphResponse, LinkOutput, NodeNamesByNodeRunId, rendered_link,
    rendered_link_carried_through_the_function_node_pool,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticPlaceOnTheWire, GraphicsFramesInFlight, PortStreamFactsOnTheWire,
};

/// Graph state.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum GraphState {
    #[default]
    Idle,
    Running,
    Stopping,
}

/// Unified graph with topology and embedded component storage.
///
/// All access goes through the query interface:
/// - `graph.query()` for read operations
/// - `graph.query()` for mutations
pub struct Graph {
    digraph: DiGraph<GraphNode, Link>,

    /// The id of the project this graph was loaded as, until then `None`.
    loaded_project_id: Option<String>,

    /// The UUID of the comp asset whose graph document this graph was loaded from.
    comp_asset: Option<uuid::Uuid>,
    /// The display name the graph document of the project this graph was loaded as writes.
    comp_display_name: Option<String>,

    /// The clock the comp this graph was loaded as runs on.
    project_clock_spec: ProjectClockSpec,
    graphics_frames_in_flight: GraphicsFramesInFlight,

    /// Whether this graph is an open project's, whose root places each of its comps.
    project_root: bool,

    /// The name an open project's root places each of its comps under; none for any other
    /// graph.
    comps_the_project_places: HashSet<String>,

    /// Each top-level comp an open project's root leaves out, since its document does not read.
    comps_that_do_not_read: Vec<streamlib_project_repository::CompThatDoesNotRead>,

    /// The node types this graph's comp resolves.
    node_types_this_project_resolves: Arc<NodeTypesOneProjectResolves>,

    /// The cast names of the nodes the loaded graph drew that the runtime does
    /// not run, which a node added live cannot take.
    node_names_the_graph_only_nodes_hold: HashSet<String>,

    /// When the graph was last compiled.
    compiled_at: Option<Instant>,

    /// Graph-level state.
    state: GraphState,

    /// The values set live on this graph's inputs, held apart from its nodes.
    live_input_values: Arc<LiveInputValuesOfAProject>,

    /// The values the Value wires into this graph's settings read at setup carry, held apart
    /// from its nodes and kept across a restart of its run.
    values_wires_carry_into_settings: Arc<ValuesWiresCarryIntoSettings>,
}

/// Why a node leaves its comp's graph, which decides what the comp forgets of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyTheNodeLeaves {
    /// Removed from the graph: every value set live on its inputs is forgotten, and the
    /// project's store forgets each kept one.
    Removed,
    /// Torn down as its comp's run ends — the comp unloaded, or held from its document
    /// after a refused start — to be put back as the graph held it: every value set live on its
    /// inputs is held.
    TornDownWithItsProjectsRun,
}

impl Default for Graph {
    fn default() -> Self {
        Self::new()
    }
}

impl Graph {
    /// Give the node `node_run_id` the slots its pin groups hold by its links and its values;
    /// answers whether a port came or went.
    pub(crate) fn reshape_the_pin_group_slots_of_the_node(
        &mut self,
        node_run_id: &NodeRunId,
    ) -> bool {
        self.digraph
            .node_indices()
            .find(|node_index| self.digraph[*node_index].id == *node_run_id)
            .is_some_and(|node_index| {
                super::nodes::reshape_the_pin_group_slots_of(&mut self.digraph, node_index)
            })
    }

    /// Grow the pin group of the node `node_run_id` holding port `port_name` of `direction` to
    /// hold it, when the slot it names is past the group's last: a link into it is judged with
    /// the port there.
    pub(crate) fn grow_the_pin_group_holding_the_port(
        &mut self,
        node_run_id: &NodeRunId,
        direction: PortDirection,
        port_name: &str,
    ) {
        if let Some(node_index) = self
            .digraph
            .node_indices()
            .find(|node_index| self.digraph[*node_index].id == *node_run_id)
        {
            super::nodes::grow_a_pin_group_to_hold_the_port(
                &mut self.digraph,
                node_index,
                direction,
                port_name,
            );
        }
    }

    /// Grow the pin group holding each of `from` and `to`, as
    /// [`Self::grow_the_pin_group_holding_the_port`] does, for a link between them to be judged.
    pub(crate) fn grow_the_pin_groups_holding_the_ends(
        &mut self,
        from: &super::OutputLinkPortRef,
        to: &super::InputLinkPortRef,
    ) {
        self.grow_the_pin_group_holding_the_port(
            from.node_run_id(),
            PortDirection::Output,
            from.port_name(),
        );
        self.grow_the_pin_group_holding_the_port(
            to.node_run_id(),
            PortDirection::Input,
            to.port_name(),
        );
    }

    /// Give the nodes of `from` and `to` the slots their links and values hold, a slot grown for
    /// a link not made given back.
    pub(crate) fn reshape_the_pin_groups_holding_the_ends(
        &mut self,
        from: &super::OutputLinkPortRef,
        to: &super::InputLinkPortRef,
    ) {
        self.reshape_the_pin_group_slots_of_the_node(from.node_run_id());
        self.reshape_the_pin_group_slots_of_the_node(to.node_run_id());
    }

    /// Refuse `value` as the count of the node `node_run_id`'s pin group named `input` when it
    /// leaves out a slot a link reaches.
    pub(crate) fn refuse_a_slot_count_leaving_out_a_linked_slot(
        &self,
        node_run_id: &NodeRunId,
        input: &str,
        value: Option<&serde_json::Value>,
    ) -> crate::core::Result<()> {
        match self
            .digraph
            .node_indices()
            .find(|node_index| self.digraph[*node_index].id == *node_run_id)
        {
            Some(node_index) => super::nodes::refuse_a_slot_count_leaving_out_a_linked_slot(
                &self.digraph,
                node_index,
                input,
                value,
            ),
            None => Ok(()),
        }
    }

    /// Create a new empty Graph that resolves the natively compiled node types alone.
    pub fn new() -> Self {
        Self::new_resolving_node_types_through(Arc::new(NodeTypesOneProjectResolves::new()))
    }

    /// Create a new empty Graph that resolves node types through its comp's lookup.
    pub fn new_resolving_node_types_through(
        node_types_this_project_resolves: Arc<NodeTypesOneProjectResolves>,
    ) -> Self {
        Self::new_of_a_project(
            node_types_this_project_resolves,
            LiveInputValuesOfAProject::default(),
        )
    }

    /// Create a new empty Graph of a comp, resolving node types through its comp's lookup
    /// and holding `live_input_values`, empty, as the values set live on its inputs.
    pub(crate) fn new_of_a_project(
        node_types_this_project_resolves: Arc<NodeTypesOneProjectResolves>,
        live_input_values: LiveInputValuesOfAProject,
    ) -> Self {
        Self {
            digraph: DiGraph::new(),
            loaded_project_id: None,
            comp_asset: None,
            comp_display_name: None,
            project_clock_spec: ProjectClockSpec::real(),
            graphics_frames_in_flight: GraphicsFramesInFlight::default(),
            project_root: false,
            comps_the_project_places: HashSet::new(),
            comps_that_do_not_read: Vec::new(),
            node_types_this_project_resolves,
            node_names_the_graph_only_nodes_hold: HashSet::new(),
            compiled_at: None,
            state: GraphState::Idle,
            live_input_values: Arc::new(live_input_values),
            values_wires_carry_into_settings: Arc::default(),
        }
    }

    /// The values set live on this graph's inputs, which change under its read lock.
    pub fn live_input_values(&self) -> &Arc<LiveInputValuesOfAProject> {
        &self.live_input_values
    }

    /// The values the Value wires into this graph's settings read at setup carry, which change
    /// under its read lock.
    pub(crate) fn values_wires_carry_into_settings(&self) -> &Arc<ValuesWiresCarryIntoSettings> {
        &self.values_wires_carry_into_settings
    }

    /// Whether input `input` of the node `node_run_id` is a setting, whose wire the engine reads
    /// in its node's place and whose values it hands the node as it hands a value set on it: one
    /// its port says is; `false` when this graph holds no such node or input.
    pub(crate) fn is_a_setting_whose_wire_the_engine_reads(
        &self,
        node_run_id: &NodeRunId,
        input: &str,
    ) -> bool {
        self.traversal()
            .v(node_run_id)
            .first()
            .and_then(|node| node.input_port(input))
            .is_some_and(|port| port.is_handed_to_its_node())
    }

    /// Whether input `input` of the node `node_run_id` is one its node is first built with as it
    /// sets up, so the node is built with what a wire into it carries once its source wrote as
    /// it set up: a setting whose wire the engine reads, or a value input of a node written as one
    /// function in Python, whose computed values are first built with what its inputs hold as the
    /// node sets up; `false` when this graph holds no such node or input.
    pub(crate) fn is_an_input_its_node_is_first_built_with(
        &self,
        node_run_id: &NodeRunId,
        input: &str,
    ) -> bool {
        self.is_a_setting_whose_wire_the_engine_reads(node_run_id, input)
            || self.is_a_value_input_of_a_python_node(node_run_id, input)
    }

    /// Whether input `input` of the node `node_run_id` is a value input of a node written as one
    /// function in Python: an input taking a wire or a value on a node of a Python type that runs
    /// as a node, which reads the wire into it itself.
    pub(crate) fn is_a_value_input_of_a_python_node(
        &self,
        node_run_id: &NodeRunId,
        input: &str,
    ) -> bool {
        self.traversal().v(node_run_id).first().is_some_and(|node| {
            node.node_kind() == Some(crate::core::descriptors::NodeKind::Process)
                && node.input_port(input).is_some_and(|port| {
                    port.input_mode == Some(crate::core::descriptors::NodeInputMode::WireOrValue)
                })
                && self
                    .node_types_this_project_resolves()
                    .runs_as_python(&node.node_type)
        })
    }

    /// Each `GraphInput` of this graph, each at its comp's top level.
    pub fn every_graph_input(&self) -> impl Iterator<Item = &GraphNode> {
        self.digraph
            .node_weights()
            .filter(|node| node.is_a_graph_input())
    }

    /// The node whose UUID is `node_uuid`: the one that stands, where another under the same UUID
    /// is on its way out of the graph beside it.
    pub fn node_by_uuid(&self, node_uuid: uuid::Uuid) -> Option<&GraphNode> {
        let under_the_uuid = || {
            self.digraph
                .node_weights()
                .filter(|node| node.node_uuid == node_uuid)
        };
        under_the_uuid()
            .find(|node| node.stands())
            .or_else(|| under_the_uuid().next())
    }

    /// Whether `link` stands: neither it nor a node it joins is pending deletion, so an edit
    /// judges the graph as it is once what is pending deletion leaves.
    pub fn stands(&self, link: &Link) -> bool {
        let the_node_stands = |node_run_id: &NodeRunId| {
            self.node_of_the_run_id(node_run_id)
                .is_none_or(GraphNode::stands)
        };
        !link.has::<PendingDeletionComponent>()
            && the_node_stands(link.source().node_run_id())
            && the_node_stands(link.to_port().node_run_id())
    }

    /// The link feeding the whole of input `input` of the node `node_run_id`.
    pub fn link_into(&self, node_run_id: &NodeRunId, input: &str) -> Option<&Link> {
        self.link_into_the_input_or_its_member(node_run_id, input, None)
    }

    /// The link feeding input `input` of the node `node_run_id` at `member`, or the whole input
    /// when `member` is `None`.
    pub fn link_into_the_input_or_its_member(
        &self,
        node_run_id: &NodeRunId,
        input: &str,
        member: Option<&str>,
    ) -> Option<&Link> {
        self.digraph.edge_weights().find(|link| {
            let to = link.to_port();
            to.node_run_id() == node_run_id && to.port_name() == input && to.member() == member
        })
    }

    /// `from`, a link's output end, under its port's current name; an end whose node or port
    /// the graph does not hold is left as given, for its refusal to name.
    pub fn output_under_its_current_name(
        &self,
        from: super::OutputLinkPortRef,
    ) -> super::OutputLinkPortRef {
        let member = from.member().map(str::to_owned);
        self.node_of_the_run_id(from.node_run_id())
            .and_then(|node| node.try_output(from.port_name()))
            .map(|current| current.at_member(member))
            .unwrap_or(from)
    }

    /// `to`, a link's input end, under its port's current name; an end whose node or port the
    /// graph does not hold is left as given, for its refusal to name.
    pub fn input_under_its_current_name(
        &self,
        to: super::InputLinkPortRef,
    ) -> super::InputLinkPortRef {
        let member = to.member().map(str::to_owned);
        self.node_of_the_run_id(to.node_run_id())
            .and_then(|node| node.try_input(to.port_name()))
            .map(|current| current.at_member(member))
            .unwrap_or(to)
    }

    /// The node `node_run_id` names, if the graph holds it.
    fn node_of_the_run_id(&self, node_run_id: &NodeRunId) -> Option<&GraphNode> {
        self.digraph
            .node_weights()
            .find(|node| &node.id == node_run_id)
    }

    /// Drop the node `node_run_id` and the links into and out of it, then forget the values set
    /// live on its inputs as `why` it leaves says; whether it was dropped. A node the graph
    /// still holds under the same UUID, one that replaced it while it was pending deletion,
    /// keeps the value set live on each input that takes the values the leaving node's did; an
    /// input whose declaration changed, such as its pin type, reads no value set on the one
    /// before.
    #[must_use]
    pub fn drop_the_node(&mut self, node_run_id: &NodeRunId, why: WhyTheNodeLeaves) -> bool {
        let leaving = self
            .node_of_the_run_id(node_run_id)
            .map(|node| (node.node_uuid, node.ports.inputs.clone()));
        let dropped = self.drop_the_node_keeping_the_values_set_live(node_run_id);
        if dropped && let Some((node_uuid, inputs_of_the_node_leaving)) = leaving {
            self.forget_the_values_a_node_leaving_leaves(
                node_uuid,
                &inputs_of_the_node_leaving,
                why,
            );
        }
        dropped
    }

    /// [`Self::drop_the_node`], forgetting no value: for a node whose replacement took its values
    /// over already, through [`Self::hand_the_values_set_live_to_the_replacement_of`].
    #[must_use]
    pub(crate) fn drop_the_node_keeping_the_values_set_live(
        &mut self,
        node_run_id: &NodeRunId,
    ) -> bool {
        !self.traversal_mut().v(node_run_id).drop().exists()
    }

    /// Forget now each value set live on the node `node_run_id`, leaving as `why` says, that the
    /// node standing under its UUID does not take, as [`Self::drop_the_node`] would once it left,
    /// so its replacement is built with the values it takes alone; whether one stands.
    pub(crate) fn hand_the_values_set_live_to_the_replacement_of(
        &self,
        node_run_id: &NodeRunId,
        why: WhyTheNodeLeaves,
    ) -> bool {
        let Some(leaving) = self.node_of_the_run_id(node_run_id) else {
            return false;
        };
        let is_replaced = self
            .node_by_uuid(leaving.node_uuid)
            .is_some_and(|node| node.stands() && node.id != leaving.id);
        if is_replaced {
            self.forget_the_values_a_node_leaving_leaves(
                leaving.node_uuid,
                &leaving.ports.inputs,
                why,
            );
        }
        is_replaced
    }

    /// Forget each value set live under `node_uuid` but on the inputs the node the graph holds
    /// under it declares as `inputs_of_the_node_leaving` do.
    fn forget_the_values_a_node_leaving_leaves(
        &self,
        node_uuid: uuid::Uuid,
        inputs_of_the_node_leaving: &[PortInfo],
        why: WhyTheNodeLeaves,
    ) {
        let replacement = self.node_by_uuid(node_uuid);
        let inputs_its_replacement_declares_alike: HashSet<String> = replacement
            .into_iter()
            .flat_map(|replacement| replacement.ports.inputs.iter())
            .filter(|input| {
                inputs_of_the_node_leaving
                    .iter()
                    .any(|leaving| leaving.takes_the_values_it_takes(input))
            })
            .map(|input| input.name.clone())
            .collect();
        self.live_input_values.forget_the_node_but_the_inputs(
            node_uuid,
            why,
            &inputs_its_replacement_declares_alike,
        );
        if why == WhyTheNodeLeaves::Removed && replacement.is_none() {
            self.values_wires_carry_into_settings
                .forget_the_node(node_uuid);
        }
    }

    /// The node types this graph's comp resolves.
    pub fn node_types_this_project_resolves(&self) -> &Arc<NodeTypesOneProjectResolves> {
        &self.node_types_this_project_resolves
    }

    // =========================================================================
    // Query Interface
    // =========================================================================

    /// Start a traversal on the graph.
    pub fn traversal(&self) -> TraversalSource<'_> {
        TraversalSource::new(&self.digraph)
    }

    /// The petgraph digraph itself, for a test of what reads it whole.
    #[cfg(test)]
    pub(crate) fn petgraph_digraph_for_a_test(&self) -> &DiGraph<GraphNode, Link> {
        &self.digraph
    }

    /// Start a mutable traversal on the graph.
    pub fn traversal_mut(&mut self) -> TraversalSourceMut<'_> {
        TraversalSourceMut::new(
            &mut self.digraph,
            &self.node_types_this_project_resolves,
            &self.node_names_the_graph_only_nodes_hold,
        )
    }

    /// The names the graph's graph-only nodes hold, which no node the graph runs may take.
    pub fn node_names_the_graph_only_nodes_hold(&self) -> &HashSet<String> {
        &self.node_names_the_graph_only_nodes_hold
    }

    /// Record the cast names of the nodes the loaded graph drew that the
    /// runtime does not run, so no node added live takes one.
    pub fn set_node_names_the_graph_only_nodes_hold(
        &mut self,
        node_names_the_graph_only_nodes_hold: HashSet<String>,
    ) {
        self.node_names_the_graph_only_nodes_hold = node_names_the_graph_only_nodes_hold;
    }

    // =========================================================================
    // Graph State
    // =========================================================================

    /// Get the current state.
    pub fn state(&self) -> GraphState {
        self.state
    }

    /// Set the graph state.
    pub fn set_state(&mut self, state: GraphState) {
        self.state = state;
    }

    /// The id of the comp this graph was loaded as, if it was loaded as one.
    pub fn loaded_project_id(&self) -> Option<&str> {
        self.loaded_project_id.as_deref()
    }

    /// Record the id of the project this graph was loaded as.
    pub fn set_loaded_project_id(&mut self, project_id: String) {
        self.loaded_project_id = Some(project_id);
    }

    /// The UUID of the comp asset whose graph document this graph was loaded from.
    pub fn comp_asset(&self) -> Option<uuid::Uuid> {
        self.comp_asset
    }

    /// Record the UUID of the comp asset whose graph document this graph was loaded from.
    pub fn set_comp_asset(&mut self, comp_asset: Option<uuid::Uuid>) {
        self.comp_asset = comp_asset;
    }

    /// Record the display name the graph document of the project this graph was loaded as writes.
    pub fn set_comp_display_name(&mut self, display_name: Option<String>) {
        self.comp_display_name = display_name;
    }

    /// The clock the comp this graph was loaded as runs on.
    pub fn project_clock_spec(&self) -> ProjectClockSpec {
        self.project_clock_spec.clone()
    }

    /// The most frames each node of the project this graph was loaded as may have on the GPU.
    pub fn graphics_frames_in_flight(&self) -> GraphicsFramesInFlight {
        self.graphics_frames_in_flight
    }

    /// Record the most frames each node of the project may have on the GPU.
    pub fn set_graphics_frames_in_flight(&mut self, frames: GraphicsFramesInFlight) {
        self.graphics_frames_in_flight = frames;
    }

    /// Whether this graph is an open project's, whose root places each of its comps.
    pub fn is_a_projects_root(&self) -> bool {
        self.project_root
    }

    /// Record whether this graph is an open project's, whose root places each of its comps.
    pub fn set_project_root(&mut self, project_root: bool) {
        self.project_root = project_root;
    }

    /// The name an open project's root places each of its comps under.
    pub fn comps_the_project_places(&self) -> &HashSet<String> {
        &self.comps_the_project_places
    }

    /// Record the name an open project's root places each of its comps under.
    pub fn set_comps_the_project_places(&mut self, comps: HashSet<String>) {
        self.comps_the_project_places = comps;
    }

    /// Record each top-level comp an open project's root leaves out, since its document does
    /// not read.
    pub fn set_comps_that_do_not_read(
        &mut self,
        comps_that_do_not_read: Vec<streamlib_project_repository::CompThatDoesNotRead>,
    ) {
        self.comps_that_do_not_read = comps_that_do_not_read;
    }

    /// One diagnostic of the project for each top-level comp its root leaves out, since its
    /// document does not read, placed at the comp.
    pub fn the_diagnostic_of_each_comp_that_does_not_read(
        &self,
    ) -> Vec<streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticOnTheWire> {
        self.comps_that_do_not_read
            .iter()
            .map(|left_out| {
                streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticOnTheWire::of(
                    streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire::LoadRefused,
                    DiagnosticPlaceOnTheWire::Comp {
                        comp: left_out.comp.clone(),
                    },
                    format!(
                        "the comp `{}` is left out while the rest of the project runs: {}",
                        left_out.comp, left_out.why
                    ),
                )
            })
            .collect()
    }

    /// The comp of the open project `node` runs in, and its own name there; `None` for a node
    /// of no comp.
    pub fn the_comp_a_node_runs_in(
        &self,
        node: &GraphNode,
    ) -> Option<super::graph_fragment_flattening::RunningNodeOfAComp> {
        if self.comps_the_project_places.is_empty() {
            return None;
        }
        let comps: HashSet<&str> = self
            .comps_the_project_places
            .iter()
            .map(String::as_str)
            .collect();
        super::graph_fragment_flattening::RunningNodeOfAComp::of_the_running_name(
            node.name_as_given.as_deref().unwrap_or(&node.display_name),
            &comps,
        )
    }

    /// Where a problem of `node` applies: in an open project, the node by its own name in the
    /// comp it runs in.
    pub fn the_diagnostic_place_of(&self, node: &GraphNode) -> DiagnosticPlaceOnTheWire {
        let (node_name, comp) = match self.the_comp_a_node_runs_in(node) {
            Some(running) => (running.own_name, Some(running.comp)),
            None => (node.display_name.clone(), None),
        };
        DiagnosticPlaceOnTheWire::Node {
            node_id: node.node_uuid.to_string(),
            node_name,
            comp,
        }
    }

    /// `node`'s own name: in an open project, its name in the comp it runs in.
    pub fn the_own_name_of(&self, node: &GraphNode) -> String {
        self.the_comp_a_node_runs_in(node)
            .map_or_else(|| node.display_name.clone(), |running| running.own_name)
    }

    /// How a message names `node`: in an open project, as `<comp>/<its own name>`.
    pub fn the_name_a_message_gives(&self, node: &GraphNode) -> String {
        match self.the_comp_a_node_runs_in(node) {
            Some(running) => format!("{}/{}", running.comp, running.own_name),
            None => node.display_name.clone(),
        }
    }

    /// Record the clock the comp this graph was loaded as runs on.
    pub fn set_project_clock_spec(&mut self, project_clock_spec: ProjectClockSpec) {
        self.project_clock_spec = project_clock_spec;
    }

    /// Get when the graph was compiled.
    pub fn compiled_at(&self) -> Option<Instant> {
        self.compiled_at
    }

    /// Mark as compiled.
    pub fn mark_compiled(&mut self) {
        self.compiled_at = Some(Instant::now());
    }

    /// Check if recompilation is needed.
    ///
    /// Returns true if the graph has never been compiled.
    /// Note: This does not track modifications after compilation - callers should
    /// call `mark_compiled()` after successful compilation and ensure this is
    /// called before making changes, or always recompile after modifications.
    pub fn needs_recompile(&self) -> bool {
        self.compiled_at.is_none()
    }
}

impl std::fmt::Debug for Graph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Graph {{ nodes: {}, edges: {} }}",
            self.digraph.node_count(),
            self.digraph.edge_count()
        )
    }
}

impl std::fmt::Display for Graph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Graph({} nodes, {} links)",
            self.digraph.node_count(),
            self.digraph.edge_count()
        )
    }
}

impl Graph {
    /// Render this graph as the `graph` operation answers it, on the machine named
    /// `machine`: the graph as it was given, so the comp's function node pool
    /// renders under `function_node_pool` rather than as a node, and each link
    /// it carries renders once, as the link it was given. A viewer's display view and its
    /// links, the viewer's rather than the project's, render not at all.
    pub(crate) fn to_graph_response(&self, machine: String) -> GraphResponse {
        let node_names = NodeNamesByNodeRunId::of(self.digraph.node_weights());
        let fed_by_input = super::WhatTheLinksIntoAnInputFeed::of_each_input_of(self);
        let unfed = super::WhatTheLinksIntoAnInputFeed::default();
        let render_a_node = |node: &GraphNode| {
            let mut rendered = GraphNodeOutput {
                inputs_waiting_for_a_value: the_inputs_a_function_node_has_no_value_for(self, node),
                ..GraphNodeOutput::from(node)
            };
            if let Some((health, diagnostics)) = self.the_health_and_diagnostics_of(node) {
                rendered.components.health = Some(health);
                rendered.components.diagnostics = diagnostics;
            }
            for (rendered_input, port) in rendered.ports.inputs.iter_mut().zip(&node.ports.inputs) {
                rendered_input.value_read = the_value_an_input_reads(
                    self,
                    node,
                    port,
                    fed_by_input
                        .get(&(node.id.clone(), port.name.clone()))
                        .unwrap_or(&unfed),
                );
                rendered_input.pin =
                    the_pin_a_port_resolves_to(self, node, port, PortDirection::Input);
            }
            for (rendered_output, port) in
                rendered.ports.outputs.iter_mut().zip(&node.ports.outputs)
            {
                rendered_output.pin =
                    the_pin_a_port_resolves_to(self, node, port, PortDirection::Output);
                rendered_output.stream_facts = node
                    .stream_facts_of_output_ports()
                    .current_facts_of(&port.name)
                    .and_then(|facts| {
                        PortStreamFactsOnTheWire::of_the_facts_on_a_port_of(
                            facts,
                            rendered_output.pin.as_ref(),
                        )
                    });
            }
            rendered
        };
        let the_pool_of_kind = |kind| {
            self.digraph
                .node_weights()
                .find(|node| {
                    is_the_function_node_pool_type(&node.node_type)
                        && FunctionNodePoolKind::of(node) == kind
                })
                .map(render_a_node)
        };
        GraphResponse {
            asset: self.comp_asset.map(|comp_asset| comp_asset.to_string()),
            display_name: self.comp_display_name.clone(),
            project_id: self.loaded_project_id.clone(),
            clock: (!self.project_clock_spec.is_the_default())
                .then_some(self.project_clock_spec.clone()),
            graphics_frames_in_flight: (!self.graphics_frames_in_flight.is_the_default())
                .then_some(self.graphics_frames_in_flight),
            project_root: self.project_root,
            comps_that_do_not_read: self.comps_that_do_not_read.clone(),
            nodes: self
                .digraph
                .node_weights()
                .filter(|node| !is_a_node_type_the_runtime_runs_for_itself(&node.node_type))
                .map(render_a_node)
                .collect(),
            links: self.links_rendered_as_given(&node_names),
            references: Vec::new(),
            machine,
            groups: Vec::new(),
            studio: None,
            function_node_pool: the_pool_of_kind(FunctionNodePoolKind::ValuesOnEachTick),
            function_node_pool_handing_messages_on: the_pool_of_kind(
                FunctionNodePoolKind::MessagesHandedOn,
            ),
            condition: None,
        }
    }

    /// Every link, in the order the graph holds them, each pair of links that
    /// carries one link through the function node pool rendered once as that
    /// link, where the link into the pool stands; each says what it converts
    /// and warns of as the judgment of its two typed ends does. A link of a viewer's display
    /// view is the viewer's, not the project's, and is left out.
    fn links_rendered_as_given(&self, node_names: &NodeNamesByNodeRunId) -> Vec<LinkOutput> {
        let conversions = self.node_types_this_project_resolves().pin_conversions();
        let verdict_on = |from: &Link, to: &Link| {
            the_verdict_on_a_link_between_typed_ends(self, &from.source, &to.target, &conversions)
        };
        let messages_of_each_link = MessagesOfEachLinkOfAGraph::read_off(self);
        LinkAsGiven::every_one_of(self)
            .into_iter()
            .map(|link_as_given| {
                let mut rendered = match &link_as_given {
                    LinkAsGiven::Itself(link) => {
                        rendered_link(link, node_names, verdict_on(link, link).as_ref())
                    }
                    LinkAsGiven::CarriedThroughTheFunctionNodePool(carried) => {
                        rendered_link_carried_through_the_function_node_pool(
                            carried,
                            node_names,
                            verdict_on(
                                carried.into_the_function_node_pool,
                                carried.out_of_the_function_node_pool,
                            )
                            .as_ref(),
                        )
                    }
                };
                rendered.components.messages =
                    messages_of_each_link.of(link_as_given.link_into_its_reader());
                rendered
            })
            .collect()
    }
}

/// The node `node_name` names once cast in `graph`, the graph of the comp
/// `project_id`, refused by name — listing the nodes it holds — when there is
/// none.
pub(crate) fn node_named_or_refused<'graph>(
    graph: &'graph Graph,
    project_id: &str,
    node_name: &str,
) -> crate::core::Result<&'graph crate::core::graph::GraphNode> {
    graph
        .traversal()
        .v_with_node_name(node_name)
        .first()
        .ok_or_else(|| {
            crate::core::Error::NodeNotFound(format!(
                "no node in the project `{project_id}` is named {node_name:?}. The project \
                 `{project_id}` holds: {}",
                node_names_listed_for_a_refusal(
                    graph
                        .traversal()
                        .v(())
                        .iter()
                        .map(|node| node.display_name.as_str())
                )
            ))
        })
}

/// Names, comma-joined in the order given for a refusal that lists them —
/// `when_empty` when there are none.
pub(crate) fn names_listed_for_a_refusal(
    names: impl IntoIterator<Item = impl AsRef<str>>,
    when_empty: &str,
) -> String {
    let listed: Vec<String> = names
        .into_iter()
        .map(|name| name.as_ref().to_string())
        .collect();
    if listed.is_empty() {
        when_empty.to_string()
    } else {
        listed.join(", ")
    }
}

/// Port names, comma-joined in the order a node declares them for a refusal
/// that lists them — `none` when it declares none.
pub(crate) fn port_names_listed_for_a_refusal<'name>(
    port_names: impl IntoIterator<Item = &'name str>,
) -> String {
    names_listed_for_a_refusal(port_names, "none")
}

/// Node names, sorted and comma-joined for a refusal that lists what a graph
/// holds — `no node` when it holds none.
pub(crate) fn node_names_listed_for_a_refusal<'name>(
    node_names: impl IntoIterator<Item = &'name str>,
) -> String {
    let mut sorted: Vec<&str> = node_names.into_iter().collect();
    sorted.sort_unstable();
    names_listed_for_a_refusal(sorted, "no node")
}
