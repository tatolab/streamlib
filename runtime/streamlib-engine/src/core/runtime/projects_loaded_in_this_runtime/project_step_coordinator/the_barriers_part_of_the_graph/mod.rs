// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The part of a project's graph inside the step barrier, read once each time
//! the coordinator tells the nodes their places on the beat: each node's step
//! progress and where it is told its place, and the links between them. A
//! viewer's display view and any node or link outside the barrier take no part,
//! but for the node whose device frames the project's clock names to drive its
//! beat: it stands outside the barrier, paced by its device, and on a free clock
//! the reactive nodes it feeds follow it as they follow any node on the beat.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::{Mutex, RwLock};

use crate::core::compiler::compiler_ops::function_node_pool::is_the_function_node_pool_type;
use crate::core::compiler::compiler_ops::shader_node_island::where_a_link_into_a_fused_shader_node_is_read;
use crate::core::context::{BeatSourceNameCast, NodesOnTheBeatAndTheirLinks, ProjectClock};
use crate::core::graph::display_view_of_a_viewer::{
    is_a_link_of_a_display_view_of_a_viewer, is_the_display_view_of_a_viewer_type,
};
use crate::core::graph::{
    FunctionNodePromotedToItsOwnProcessComponent, Graph, GraphEdgeWithComponents, GraphNode,
    GraphNodeWithComponents, GraphWeight, Link,
    LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent, NodeMetrics,
    OutOfProcessLinkWiringComponent, StepProgressOfOneNode, StepProgressOfOneNodeComponent,
    StepProgressReadingOfOneNode,
};
use crate::core::nodes::{
    NotHandedToTheFarSide, OutOfProcessLinkWiringEnvelope, PlaceOnTheBeatToldToAFarSide,
};
use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeatSource;

/// A node's step progress as its host and, for a node run in a helper
/// process, its helper wrote it.
pub(super) fn step_progress_of_a_node(node: &GraphNode) -> StepProgressReadingOfOneNode {
    let step_progress_of_its_host = node
        .get::<StepProgressOfOneNodeComponent>()
        .map(|step_progress| step_progress.0.reading())
        .unwrap_or_default();
    match node
        .get::<NodeMetrics>()
        .and_then(|metrics| metrics.loss_counts.step_progress_its_helper_process_wrote())
    {
        Some(written_by_its_helper_process) => step_progress_of_its_host
            .with_what_its_helper_process_wrote(written_by_its_helper_process),
        None => step_progress_of_its_host,
    }
}

/// The beat inbound links a node was told and took: on its host, or, for a
/// node run in a helper process, by that helper; `None` until it was.
pub(super) fn beat_inbound_link_ids_told_to_a_node(node: &GraphNode) -> Option<Arc<[String]>> {
    match node.get::<OutOfProcessLinkWiringComponent>() {
        Some(link_wiring) => link_wiring.0.beat_inbound_link_ids_its_far_side_was_told(),
        None => node
            .get::<StepProgressOfOneNodeComponent>()?
            .0
            .beat_inbound_link_ids(),
    }
}

/// One link of a graph as it is read: by the id its channel is wired under at the node that
/// reads it, and its source's and that node's node run ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OneLinkOfTheGraph {
    pub(super) link_id: String,
    pub(super) source_node_run_id: String,
    pub(super) destination_node_run_id: String,
    /// Whether its source is a helper evaluating function nodes: one in a process of its own,
    /// or a function node pool, whose answer for a tick each node on that tick reads.
    pub(super) carries_what_a_function_node_answers: bool,
}

impl OneLinkOfTheGraph {
    /// The node run ids of its source and its destination.
    pub(super) fn ends(&self) -> (&str, &str) {
        (&self.source_node_run_id, &self.destination_node_run_id)
    }
}

/// Where a node is told its place on the beat.
#[derive(Clone)]
pub(super) enum WhereANodeIsTold {
    /// On this process's host, directly.
    ItsHost(Arc<StepProgressOfOneNode>),
    /// In its helper process, through its lifecycle commands.
    ItsHelperProcess(Arc<OutOfProcessLinkWiringEnvelope>),
}

/// One node inside the step barrier.
pub(super) struct OneNodeInsideTheBarrier {
    pub(super) node_run_id: String,
    pub(super) step_progress: StepProgressReadingOfOneNode,
    /// `None` for a node that has neither host nor helper to tell yet.
    pub(super) told_at: Option<WhereANodeIsTold>,
}

/// The nodes inside the step barrier of a project's graph, and the links
/// between two of them.
pub(crate) struct TheBarriersPartOfTheGraph {
    pub(super) nodes: Vec<OneNodeInsideTheBarrier>,
    /// The links between two of its nodes, and from the beat source to one.
    pub(super) links: Vec<OneLinkOfTheGraph>,
    /// The node the project's clock names, by its name, to drive its beat
    /// with its device's frames, as the graph holds it now.
    pub(super) beat_source: BeatSourceResolution,
}

/// The node a project clock's beat source names, found by its name among the
/// graph's nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BeatSourceResolution {
    /// The clock names no beat source.
    NoneNamed,
    /// The node of this node run id, in this process or placed in a helper, which drives the
    /// beat.
    TheNode { node_run_id: String },
    /// The clock names a presenter, whose pictures drive the beat, and no node.
    APresenter,
    /// No node in the graph has the name the clock gives; the timer drives
    /// the beat.
    NamesNoNode { node_name: String },
    /// Nodes of several comps have the own name the clock gives, and none runs under it; the
    /// timer drives the beat.
    NamesANodeOfSeveralComps { node_name: String },
}

/// A node a beat source may name: by the name it runs under, `<comp>/<own name>` in an open
/// project, or by its own name in its comp, as that comp's links name it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ANodeABeatSourceMayName<'node> {
    pub(crate) node_run_id: &'node str,
    pub(crate) running_name: &'node str,
    pub(crate) own_name: &'node str,
}

impl BeatSourceResolution {
    /// The node `source` names among `nodes`: the first that runs under the name, else the one
    /// node whose own name in its comp it is.
    pub(crate) fn of<'node>(
        source: Option<&ProjectBeatSource>,
        nodes: impl Iterator<Item = ANodeABeatSourceMayName<'node>>,
    ) -> Self {
        let node_name = match source {
            None => return Self::NoneNamed,
            Some(ProjectBeatSource::Presenter) => return Self::APresenter,
            Some(ProjectBeatSource::Node(node_name)) => node_name,
        };
        let name_cast = BeatSourceNameCast::of(node_name);
        let mut of_that_own_name = Vec::new();
        for node in nodes {
            if name_cast.names_the_node(node.running_name) {
                return Self::TheNode {
                    node_run_id: node.node_run_id.to_owned(),
                };
            }
            if name_cast.names_the_node(node.own_name) {
                of_that_own_name.push(node.node_run_id);
            }
        }
        let node_name = node_name.to_owned();
        match of_that_own_name.as_slice() {
            [node_run_id] => Self::TheNode {
                node_run_id: (*node_run_id).to_owned(),
            },
            [] => Self::NamesNoNode { node_name },
            _ => Self::NamesANodeOfSeveralComps { node_name },
        }
    }

    /// The node run id of the node whose frames drive the beat.
    pub(crate) fn node_run_id(&self) -> Option<&str> {
        match self {
            Self::TheNode { node_run_id } => Some(node_run_id),
            _ => None,
        }
    }

    /// Warn of a beat source that names no node whose frames can drive the
    /// beat, so the timer drives it.
    pub(crate) fn warn_when_it_drives_nothing(&self) {
        match self {
            Self::NamesNoNode { node_name } => tracing::warn!(
                "the project's clock names `{node_name}` as the node whose device frames drive \
                 its beat, but no node in the project has that name, so the beat's timer drives it"
            ),
            Self::NamesANodeOfSeveralComps { node_name } => tracing::warn!(
                "the project's clock names `{node_name}` as the node whose device frames drive \
                 its beat, but nodes of several comps have that name, so the beat's timer drives \
                 it; name it as `<comp>/{node_name}`"
            ),
            Self::NoneNamed | Self::TheNode { .. } | Self::APresenter => {}
        }
    }
}

/// `link` at each node that reads its channel: the reader of each island calling the function
/// node it feeds, under that read's own identity, the host of the shader node island its shader
/// node is fused into, or the node it feeds itself.
fn a_link_where_it_is_read(graph: &Graph, link: &Link) -> Vec<OneLinkOfTheGraph> {
    let source = link.source().node_run_id();
    let carries_what_a_function_node_answers =
        graph.traversal().v(source).first().is_some_and(|node| {
            node.has::<FunctionNodePromotedToItsOwnProcessComponent>()
                || is_the_function_node_pool_type(&node.node_type)
        });
    let read_at = |link_id: String, destination: &str| OneLinkOfTheGraph {
        link_id,
        source_node_run_id: source.to_string(),
        destination_node_run_id: destination.to_owned(),
        carries_what_a_function_node_answers,
    };
    if let Some(read_through) =
        link.get::<LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent>()
    {
        return read_through
            .reads_by_island_link
            .iter()
            .map(|read| {
                read_at(
                    read.wiring_link_id.to_string(),
                    read.reader_input_port.node_run_id().as_str(),
                )
            })
            .collect();
    }
    let read_by_the_host_of_a_shader_node_island =
        where_a_link_into_a_fused_shader_node_is_read(graph, link);
    let destination = read_by_the_host_of_a_shader_node_island
        .as_ref()
        .unwrap_or(link.to_port())
        .node_run_id();
    vec![read_at(link.id.to_string(), destination.as_str())]
}

impl TheBarriersPartOfTheGraph {
    /// The nodes on the beat, at `depth_of_each_node`, and its links, those of
    /// nodes off the beat among them.
    pub(super) fn with_the_depths_on_the_beat(
        &self,
        depth_of_each_node: BTreeMap<String, u32>,
    ) -> NodesOnTheBeatAndTheirLinks {
        NodesOnTheBeatAndTheirLinks {
            depth_of_each_node,
            links: self
                .links
                .iter()
                .map(|link| {
                    (
                        link.source_node_run_id.clone(),
                        link.destination_node_run_id.clone(),
                    )
                })
                .collect(),
        }
    }

    /// Read the part of `graph` inside the step barrier.
    pub(crate) fn read_off(graph: &Graph) -> Self {
        let nodes: Vec<OneNodeInsideTheBarrier> = graph
            .traversal()
            .v(())
            .iter()
            .filter(|node| !is_the_display_view_of_a_viewer_type(&node.node_type))
            .map(|node| (node, step_progress_of_a_node(node)))
            .filter(|(_, step_progress)| !step_progress.stands_outside_the_step_barrier)
            .map(|(node, step_progress)| OneNodeInsideTheBarrier {
                node_run_id: node.id().to_string(),
                step_progress,
                told_at: match (
                    node.get::<OutOfProcessLinkWiringComponent>(),
                    node.get::<StepProgressOfOneNodeComponent>(),
                ) {
                    (Some(link_wiring), _) => {
                        Some(WhereANodeIsTold::ItsHelperProcess(link_wiring.0.clone()))
                    }
                    (None, Some(step_progress)) => {
                        Some(WhereANodeIsTold::ItsHost(step_progress.0.clone()))
                    }
                    (None, None) => None,
                },
            })
            .collect();
        let graph_nodes = graph
            .traversal()
            .v(())
            .iter()
            .map(|node| (node, graph.the_own_name_of(node)))
            .collect::<Vec<_>>();
        let beat_source = BeatSourceResolution::of(
            graph.project_clock_spec().beat_source(),
            graph_nodes
                .iter()
                .map(|(node, own_name)| ANodeABeatSourceMayName {
                    node_run_id: node.id(),
                    running_name: node.display_name.as_str(),
                    own_name,
                }),
        );
        let beat_source_node_run_id = beat_source.node_run_id();
        let node_run_ids_inside_the_barrier: HashSet<&str> =
            nodes.iter().map(|node| node.node_run_id.as_str()).collect();
        let is_inside_the_barrier =
            |node_run_id: &str| node_run_ids_inside_the_barrier.contains(node_run_id);
        let is_the_beat_source = |node_run_id: &str| beat_source_node_run_id == Some(node_run_id);
        let links = graph
            .traversal()
            .e(())
            .iter()
            .filter(|link| !is_a_link_of_a_display_view_of_a_viewer(graph, link))
            .flat_map(|link| a_link_where_it_is_read(graph, link))
            .filter(|link| {
                (is_inside_the_barrier(&link.source_node_run_id)
                    || is_the_beat_source(&link.source_node_run_id))
                    && is_inside_the_barrier(&link.destination_node_run_id)
            })
            .collect();
        Self {
            nodes,
            links,
            beat_source,
        }
    }

    /// Its nodes by how they run on a clock that runs `how_the_clock_runs`.
    pub(super) fn its_nodes_by_how_they_run(
        &self,
        how_the_clock_runs: HowTheProjectsClockRuns,
    ) -> TheBarriersNodesByHowTheyRun<'_> {
        let mut by_how_they_run = TheBarriersNodesByHowTheyRun {
            roots_of_the_beat: BTreeSet::new(),
            reactive_node_ids: BTreeSet::new(),
            where_each_is_told: HashMap::new(),
        };
        if how_the_clock_runs == HowTheProjectsClockRuns::RunningFree
            && let Some(beat_source_node_run_id) = self.beat_source.node_run_id()
        {
            by_how_they_run
                .roots_of_the_beat
                .insert(beat_source_node_run_id.to_owned());
        }
        for node in &self.nodes {
            if how_the_clock_runs.makes_a_root_of_the_beat_of(&node.step_progress) {
                by_how_they_run
                    .roots_of_the_beat
                    .insert(node.node_run_id.clone());
            } else if node.step_progress.runs_when_an_input_arrives() {
                by_how_they_run
                    .reactive_node_ids
                    .insert(node.node_run_id.clone());
            }
            if let Some(told_at) = &node.told_at {
                by_how_they_run.where_each_is_told.insert(
                    &node.node_run_id,
                    ANodeToTell {
                        told_at,
                        waits_at_depth: node.step_progress.waits_at_depth,
                    },
                );
            }
        }
        by_how_they_run
    }
}

/// The turn each telling of a project's nodes their places on the beat takes,
/// from its look at how the project's clock runs and its reading of the graph
/// to the last node it tells: a compile's and the step coordinator's, so no
/// telling read off an older graph lands after one read off a newer; and the
/// turn a change of how the clock runs takes, so no telling of the way it ran
/// before lands after it.
///
/// Lock order: this turn first, then the project clock's locks, then the
/// graph's read lock, which is let go before any node is told. No telling
/// waits on a node in its turn, and none is begun holding the graph's lock or
/// the clock's.
#[derive(Default)]
pub(crate) struct OneTellingOfThePlacesOnTheBeatAtATime {
    turn: Mutex<()>,
    #[cfg(test)]
    the_step_coordinators_tellings_on_a_free_clock_held: AtomicBool,
}

impl OneTellingOfThePlacesOnTheBeatAtATime {
    /// Read the part of `graph` inside the step barrier and its nodes by how
    /// they run on a clock that runs as `how_the_clock_runs`, then `tell` its
    /// nodes their places from them, in this telling's turn, when
    /// `project_clock` runs so in it; `None`, telling nothing, when it runs
    /// the other way.
    pub(super) fn read_off_and_tell_while_the_clock_runs<R>(
        &self,
        project_clock: &ProjectClock,
        how_the_clock_runs: HowTheProjectsClockRuns,
        graph: &RwLock<Graph>,
        tell: impl FnOnce(&TheBarriersPartOfTheGraph, TheBarriersNodesByHowTheyRun<'_>) -> R,
    ) -> Option<R> {
        let _turn = self.turn.lock();
        if HowTheProjectsClockRuns::now_on(project_clock) != how_the_clock_runs {
            return None;
        }
        let the_barriers_part = TheBarriersPartOfTheGraph::read_off(&graph.read());
        let by_how_they_run = the_barriers_part.its_nodes_by_how_they_run(how_the_clock_runs);
        Some(tell(&the_barriers_part, by_how_they_run))
    }

    /// Run `change`, which may move the project's clock behind the step
    /// barrier or out of it, in this telling's turn.
    pub(crate) fn change_how_the_clock_runs<R>(&self, change: impl FnOnce() -> R) -> R {
        let _turn = self.turn.lock();
        change()
    }

    /// Whether the step coordinator tells the reactive nodes their beat
    /// inbound links while the project's clock runs free: always, but in a
    /// test that holds its tellings off to watch a compile's alone.
    pub(super) fn lets_the_step_coordinator_tell_on_a_free_clock(&self) -> bool {
        #[cfg(test)]
        {
            !self
                .the_step_coordinators_tellings_on_a_free_clock_held
                .load(Ordering::Relaxed)
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    /// Hold off the step coordinator's tellings on a free clock from here on,
    /// so a test watches what a compile tells alone; the coordinator notes on
    /// the clock no node its beat source names meanwhile either.
    #[cfg(test)]
    pub(crate) fn hold_off_the_step_coordinators_tellings_on_a_free_clock(&self) {
        self.the_step_coordinators_tellings_on_a_free_clock_held
            .store(true, Ordering::Relaxed);
    }
}

/// How a project's clock runs, which decides the nodes a reactive node follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HowTheProjectsClockRuns {
    /// Behind the step barrier, where every continuous node runs once each step.
    SteppingBehindTheBarrier,
    /// Free of the step barrier, where a continuous node that declares no
    /// interval runs once on each tick of the beat, and one on an interval of
    /// its own keeps its own timing.
    RunningFree,
}

impl HowTheProjectsClockRuns {
    /// How `project_clock` runs now.
    fn now_on(project_clock: &ProjectClock) -> Self {
        if project_clock.runs_behind_the_step_barrier() {
            Self::SteppingBehindTheBarrier
        } else {
            Self::RunningFree
        }
    }

    /// Whether a node of `step_progress` is one a reactive node fed by it
    /// follows on a clock that runs so: behind the step barrier, a continuous
    /// node; free of it, a continuous node that declares no interval.
    fn makes_a_root_of_the_beat_of(self, step_progress: &StepProgressReadingOfOneNode) -> bool {
        match self {
            Self::SteppingBehindTheBarrier => {
                step_progress.finishes_every_step && !step_progress.runs_when_an_input_arrives()
            }
            Self::RunningFree => step_progress.runs_on_the_projects_beat(),
        }
    }
}

/// Where one node inside the step barrier is told its place on the beat, and
/// the depth it last noted it waits at.
pub(super) struct ANodeToTell<'part> {
    pub(super) told_at: &'part WhereANodeIsTold,
    pub(super) waits_at_depth: u32,
}

/// The nodes inside the step barrier by how they run on one clock.
pub(super) struct TheBarriersNodesByHowTheyRun<'part> {
    /// The nodes a reactive node fed by one follows.
    pub(super) roots_of_the_beat: BTreeSet<String>,
    /// The reactive nodes.
    pub(super) reactive_node_ids: BTreeSet<String>,
    /// Each node with a host or a helper process to tell its place, by node
    /// run id. A node given neither yet is classified all the same, so it
    /// counts in every other node's place, and is told its own once it has
    /// one.
    pub(super) where_each_is_told: HashMap<&'part str, ANodeToTell<'part>>,
}

/// Tell the helper process of the node `node_run_id`, through `link_wiring`,
/// its place in each step: a helper not set up yet is told once it is, as the
/// next step opens, and a refusal is logged as `what_it_is_told` not told.
pub(super) fn tell_a_helper_process_its_place_in_each_step(
    node_run_id: &str,
    link_wiring: &OutOfProcessLinkWiringEnvelope,
    told: &PlaceOnTheBeatToldToAFarSide,
    what_it_is_told: &str,
) {
    log_what_a_helper_process_was_not_told(
        node_run_id,
        link_wiring.tell_a_far_side_past_its_setup_command_its_place_in_each_step(told),
        what_it_is_told,
    );
}

/// Log a refusal of the helper process of the node `node_run_id` as `what_it_is_told` not told;
/// a helper not set up yet refused nothing.
pub(super) fn log_what_a_helper_process_was_not_told(
    node_run_id: &str,
    told: std::result::Result<(), NotHandedToTheFarSide>,
    what_it_is_told: &str,
) {
    match told {
        Ok(()) | Err(NotHandedToTheFarSide::NotSetUpYet) => {}
        Err(NotHandedToTheFarSide::Refused(refusal)) => {
            tracing::debug!(
                "the helper process of the node `{node_run_id}` was not told {what_it_is_told}: \
                 {refusal}"
            );
        }
    }
}

#[cfg(test)]
mod tests;
