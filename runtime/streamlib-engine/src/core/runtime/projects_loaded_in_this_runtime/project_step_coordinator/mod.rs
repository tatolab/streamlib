// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The step barrier of a project whose clock steps: one thread opens each step
//! and closes it once every node finished it and nothing written in it is
//! still in flight. A scaled clock is behind the barrier only while it runs
//! faster than real time. While the clock runs free, a real clock always, the
//! thread opens no step. It tells each reactive node which of its inbound links
//! follow the project's beat, again whenever the graph changes them, fails each
//! node with a graphics frame the GPU hangs on, and, on a clock that names a
//! node whose device frames drive its beat, publishes the tick of each frame
//! that node writes.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::RwLock;

use crate::core::context::{GpuContext, ProjectClock};
use crate::core::descriptors::PinType;
use crate::core::graph::display_view_of_a_viewer::{
    is_a_link_of_a_display_view_of_a_viewer, is_the_display_view_of_a_viewer_type,
};
use crate::core::graph::{
    Graph, GraphEdgeWithComponents, GraphNode, GraphNodeWithComponents, GraphWeight,
    LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent, LinkState, LinkStateComponent,
    NodeMetrics, StateComponent, StepProgressReadingOfOneNode,
};
use crate::core::media_clock::MediaClock;
use crate::core::nodes::NodeState;
use crate::core::runtime::LoadedProjectInThisRuntime;
use crate::core::{Error, Result};

mod beat_inbound_links;
mod following_the_beat_source;
mod the_barriers_part_of_the_graph;
mod waves;
use beat_inbound_links::{
    beat_inbound_links_to_tell_the_reactive_nodes, tell_the_reactive_nodes_their_beat_inbound_links,
};
use following_the_beat_source::FollowingTheBeatSource;
pub(crate) use the_barriers_part_of_the_graph::{
    BeatSourceResolution, OneTellingOfThePlacesOnTheBeatAtATime,
};
use the_barriers_part_of_the_graph::{
    HowTheProjectsClockRuns, TheBarriersNodesByHowTheyRun, TheBarriersPartOfTheGraph,
    beat_inbound_link_ids_told_to_a_node, step_progress_of_a_node,
};
use waves::{
    depths_of_the_continuous_nodes_and_their_followers, depths_to_tell_the_nodes_in_each_step,
    tell_the_nodes_their_depths_in_each_step,
};

/// Longest the coordinator waits for a node to note progress before it reads
/// the ledger again.
const STEP_COORDINATOR_LEDGER_RECHECK: Duration = Duration::from_millis(5);

/// Longest the coordinator waits for the project's nodes to start before it
/// looks for a stop or a failed node again.
const STEP_COORDINATOR_START_RECHECK: Duration = Duration::from_millis(100);

/// Longest the coordinator waits, while its clock runs free of the barrier, is
/// held, or a paced step is not due, before it looks at the clock and for a stop again.
const STEP_COORDINATOR_CLOCK_RECHECK: Duration = Duration::from_millis(50);

/// One node's entry on a project's step ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepLedgerEntryOfOneNode {
    pub(crate) display_name: String,
    pub(crate) step_progress: StepProgressReadingOfOneNode,
    pub(crate) has_failed: bool,
    /// Whether a new helper is being started in place of one that died, for
    /// a node not paced by real time.
    pub(crate) is_restarting_its_helper_inside_the_barrier: bool,
}

impl StepLedgerEntryOfOneNode {
    /// Whether the node will never finish a callback again.
    fn has_ended(&self) -> bool {
        self.has_failed || self.step_progress.panicked_mid_callback
    }
}

/// One link's bag counts on a project's step ledger: what its producer wrote,
/// and what its destination took or lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct StepLedgerEntryOfOneLink {
    pub(crate) written_bags: u64,
    pub(crate) taken_bags: u64,
    pub(crate) dropped_bags: u64,
    /// Whether the link's destination is subscribed, so every bag written
    /// from here on reaches it.
    pub(crate) is_wired: bool,
    /// Whether a new helper of the link's destination is being started in
    /// place of one that died, so a bag written now may never reach it.
    pub(crate) destination_is_restarting_its_helper: bool,
}

impl StepLedgerEntryOfOneLink {
    /// Bags written and neither taken nor lost yet.
    fn bags_in_flight(&self) -> u64 {
        self.written_bags
            .saturating_sub(self.taken_bags.saturating_add(self.dropped_bags))
    }
}

/// A project's step ledger as read at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct StepLedgerReading {
    pub(crate) nodes_by_node_run_id: BTreeMap<String, StepLedgerEntryOfOneNode>,
    pub(crate) links_by_link_id: BTreeMap<String, StepLedgerEntryOfOneLink>,
    /// Links in the graph left off the balance on this reading.
    pub(crate) link_ids_off_the_balance: BTreeSet<String>,
}

impl StepLedgerReading {
    /// Read the ledger off `graph`: each node's step progress and state, and
    /// each link's producer's written count beside its destination's taken and
    /// dropped counts.
    ///
    /// A link into a node that runs in each step, a continuous node or a
    /// reactive node following them, is left off. A continuous node takes what
    /// waits for it when it next runs, never within the step that wrote it. A
    /// follower takes what reached it only once the step's wave opens to its
    /// depth, and that wave opens only once the earlier waves' links settle, so
    /// a link into it on the balance would hold its own wave closed. So is a
    /// link into a windowed port, which takes its bags only
    /// once they fill a window, however many steps that spans, unless the
    /// port's node, on its host or in its helper process, was told and took the
    /// link as one of its beat inbound links and has not yet noted that it
    /// follows the steps: until it does, the link holds
    /// the step as any link into a reactive node does, so a window that fills
    /// in a step is taken in that step. So is a link to
    /// or from a node paced by real time, which stands outside the barrier.
    /// A link into a function node evaluated in its readers' islands is
    /// balanced once for each reader's read of its channel, under that read's
    /// identity, since the function node takes nothing itself.
    /// A viewer's display view is the viewer's, never the project's, so no step
    /// waits on it or on its link.
    pub(crate) fn read_off(graph: &Graph) -> Self {
        let mut reading = Self::default();
        let mut node_run_ids_that_take_bags_on_their_own_pace = std::collections::HashSet::new();
        let mut written_bags_by_output_port: HashMap<(String, String), u64> = HashMap::new();
        let mut taken_and_dropped_bags_by_link_id: HashMap<String, (u64, u64)> = HashMap::new();
        let mut link_ids_into_a_windowed_port = std::collections::HashSet::new();
        let mut beat_inbound_link_ids_of_nodes_not_following_the_steps_yet =
            std::collections::HashSet::new();
        let mut node_run_ids_paced_by_real_time = std::collections::HashSet::new();
        let mut node_run_ids_restarting_their_helper = std::collections::HashSet::new();
        for node in graph.traversal().v(()).iter() {
            if is_the_display_view_of_a_viewer_type(&node.node_type) {
                continue;
            }
            let metrics = node.get::<NodeMetrics>();
            let node_state = node.get::<StateComponent>().map(StateComponent::current);
            if node_state == Some(NodeState::Restarting) {
                node_run_ids_restarting_their_helper.insert(node.id().to_string());
            }
            let step_progress = step_progress_of_a_node(node);
            if step_progress.stands_outside_the_step_barrier {
                node_run_ids_paced_by_real_time.insert(node.id().to_string());
            }
            if step_progress.finishes_every_step {
                node_run_ids_that_take_bags_on_their_own_pace.insert(node.id().to_string());
            } else if !step_progress.stands_outside_the_step_barrier
                && let Some(told_beat_inbound_link_ids) = beat_inbound_link_ids_told_to_a_node(node)
            {
                beat_inbound_link_ids_of_nodes_not_following_the_steps_yet
                    .extend(told_beat_inbound_link_ids.iter().cloned());
            }
            reading.nodes_by_node_run_id.insert(
                node.id().to_string(),
                StepLedgerEntryOfOneNode {
                    display_name: node.display_name.clone(),
                    step_progress,
                    has_failed: node_state == Some(NodeState::Error),
                    is_restarting_its_helper_inside_the_barrier: node_state
                        == Some(NodeState::Restarting)
                        && !step_progress.stands_outside_the_step_barrier,
                },
            );
            let Some(metrics) = metrics else {
                continue;
            };
            let loss_counts = metrics.loss_counts.loss_count_snapshot();
            for (output_port, written_bags) in loss_counts.written_bags_by_output_port {
                written_bags_by_output_port
                    .insert((node.id().to_string(), output_port), written_bags);
            }
            for (link_id, taken_bags) in loss_counts.taken_bags_by_inbound_link {
                taken_and_dropped_bags_by_link_id
                    .entry(link_id)
                    .or_default()
                    .0 = taken_bags;
            }
            link_ids_into_a_windowed_port
                .extend(loss_counts.discarded_samples_by_inbound_link.into_keys());
            for (link_id, dropped_bags) in loss_counts.dropped_bags_by_inbound_link {
                taken_and_dropped_bags_by_link_id
                    .entry(link_id)
                    .or_default()
                    .1 = dropped_bags;
            }
        }
        for link in graph.traversal().e(()).iter() {
            if is_a_link_of_a_display_view_of_a_viewer(graph, link) {
                reading.link_ids_off_the_balance.insert(link.id.to_string());
                continue;
            }
            let is_wired = link
                .get::<LinkStateComponent>()
                .map_or(link.state, |link_state| link_state.0)
                == LinkState::Wired;
            let source_node_run_id = link.source().node_run_id().as_str();
            let written_bags = written_bags_by_output_port
                .get(&(
                    source_node_run_id.to_string(),
                    link.source().port_name().to_string(),
                ))
                .copied()
                .unwrap_or_default();
            // Each read is counted under its wiring link id.
            let wiring_link_ids_with_their_reader = link
                .get::<LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent>()
                .map(|read_through| {
                    read_through
                        .reads_by_island_link
                        .iter()
                        .map(|read| {
                            (
                                read.wiring_link_id.to_string(),
                                read.reader_input_port.node_run_id().as_str(),
                            )
                        })
                        .collect::<Vec<_>>()
                });
            if wiring_link_ids_with_their_reader.is_some() {
                reading.link_ids_off_the_balance.insert(link.id.to_string());
            }
            let balanced_links = wiring_link_ids_with_their_reader.unwrap_or_else(|| {
                vec![(link.id.to_string(), link.to_port().node_run_id().as_str())]
            });
            for (balanced_link_id, destination_node_run_id) in balanced_links {
                let into_a_windowed_port_that_takes_its_bags_on_its_own_pace =
                    link_ids_into_a_windowed_port.contains(balanced_link_id.as_str())
                        && !beat_inbound_link_ids_of_nodes_not_following_the_steps_yet
                            .contains(balanced_link_id.as_str());
                if node_run_ids_that_take_bags_on_their_own_pace.contains(destination_node_run_id)
                    || into_a_windowed_port_that_takes_its_bags_on_its_own_pace
                    || node_run_ids_paced_by_real_time.contains(source_node_run_id)
                    || node_run_ids_paced_by_real_time.contains(destination_node_run_id)
                {
                    reading.link_ids_off_the_balance.insert(balanced_link_id);
                    continue;
                }
                let (taken_bags, dropped_bags) = taken_and_dropped_bags_by_link_id
                    .get(balanced_link_id.as_str())
                    .copied()
                    .unwrap_or_default();
                reading.links_by_link_id.insert(
                    balanced_link_id,
                    StepLedgerEntryOfOneLink {
                        written_bags,
                        taken_bags,
                        dropped_bags,
                        is_wired,
                        destination_is_restarting_its_helper: node_run_ids_restarting_their_helper
                            .contains(destination_node_run_id),
                    },
                );
            }
        }
        reading
    }

    /// The display name of a node that failed or panicked, when one has.
    pub(crate) fn a_failed_node(&self) -> Option<&str> {
        self.nodes_by_node_run_id
            .values()
            .find(|node| node.has_ended())
            .map(|node| node.display_name.as_str())
    }

    /// Whether the node `node_run_id` will run no more in step `step_index`:
    /// it finished it, ended, is restarting its helper, or is no longer on
    /// the ledger.
    pub(crate) fn has_finished_the_step(&self, node_run_id: &str, step_index: u64) -> bool {
        self.nodes_by_node_run_id
            .get(node_run_id)
            .is_none_or(|node| {
                node.has_ended()
                    || node.is_restarting_its_helper_inside_the_barrier
                    || node.step_progress.lets_the_step_close(step_index)
            })
    }

    /// Whether step `step_index` closes on this reading: no node inside the
    /// barrier restarting its helper, every node idle, every node that
    /// finishes every step finished it, and every link carries no bag beyond the ones `in_flight_before_the_ledger_saw_it` holds.
    pub(crate) fn lets_the_step_close(
        &self,
        step_index: u64,
        in_flight_before_the_ledger_saw_it: &StepLedgerLinkBaselines,
    ) -> bool {
        self.nodes_by_node_run_id.values().all(|node| {
            !node.is_restarting_its_helper_inside_the_barrier
                && node.step_progress.lets_the_step_close(step_index)
        }) && self.links_by_link_id.iter().all(|(link_id, link)| {
            link.bags_in_flight()
                <= in_flight_before_the_ledger_saw_it.bags_in_flight_when_first_seen(link_id)
        })
    }
}

/// The bags each link held in flight when its destination subscribed: a link
/// wired mid-run joins with whatever its producer wrote before it, and a link
/// whose destination's helper was restarted with whatever the dead helper
/// left unread, neither of which will ever reach it. A baseline only falls
/// after that, to what the link holds in flight once its destination takes a
/// bag the baseline counted as never reaching it.
#[derive(Debug, Default)]
pub(crate) struct StepLedgerLinkBaselines {
    bags_in_flight_by_link_id: HashMap<String, u64>,
}

impl StepLedgerLinkBaselines {
    /// Follow the links of `reading`: a link not wired yet, or whose
    /// destination is restarting its helper, is baselined at what it holds in
    /// flight now; a wired one keeps the baseline it had when it was first seen
    /// so, also while it is off the balance, lowered to what it holds in
    /// flight whenever that is less; and a link gone from the graph is
    /// forgotten.
    pub(crate) fn follow_the_links_in(&mut self, reading: &StepLedgerReading) {
        self.bags_in_flight_by_link_id.retain(|link_id, _| {
            reading.links_by_link_id.contains_key(link_id)
                || reading.link_ids_off_the_balance.contains(link_id)
        });
        for (link_id, link) in &reading.links_by_link_id {
            if link.is_wired && !link.destination_is_restarting_its_helper {
                let baseline = self
                    .bags_in_flight_by_link_id
                    .entry(link_id.clone())
                    .or_insert_with(|| link.bags_in_flight());
                *baseline = (*baseline).min(link.bags_in_flight());
            } else {
                self.bags_in_flight_by_link_id
                    .insert(link_id.clone(), link.bags_in_flight());
            }
        }
    }

    fn bags_in_flight_when_first_seen(&self, link_id: &str) -> u64 {
        self.bags_in_flight_by_link_id
            .get(link_id)
            .copied()
            .unwrap_or_default()
    }
}

/// Tell each node of `graph` that runs in each step its depth, and each
/// reactive node which of its inbound links come from nodes that run in each
/// step, in `turn`, while `project_clock` runs behind the step barrier: the
/// depth first, so a node that follows the steps from here on waits at the
/// wave it was told. The clock's frame program compile point is told each
/// node's depth too, as its collections follow the waves.
fn tell_the_nodes_their_places_in_each_step(
    graph: &RwLock<Graph>,
    turn: &OneTellingOfThePlacesOnTheBeatAtATime,
    project_clock: &ProjectClock,
) {
    turn.read_off_and_tell_while_the_clock_runs(
        project_clock,
        HowTheProjectsClockRuns::SteppingBehindTheBarrier,
        graph,
        |the_barriers_part, by_how_they_run| {
            let ThePlacesOnTheBeat {
                beat_inbound_links,
                depths,
            } = the_places_on_the_beat(the_barriers_part, &by_how_they_run);
            tell_the_nodes_their_depths_in_each_step(depths_to_tell_the_nodes_in_each_step(
                &by_how_they_run,
                &depths,
            ));
            project_clock
                .frame_program_compile_point()
                .tell_the_depths_on_the_beat(depths);
            tell_the_reactive_nodes_their_beat_inbound_links(
                beat_inbound_links_to_tell_the_reactive_nodes(&by_how_they_run, beat_inbound_links),
                HowTheProjectsClockRuns::SteppingBehindTheBarrier,
            );
        },
    );
}

/// Tell each reactive node of `graph` which of its inbound links come from
/// nodes on the beat, and the clock's frame program compile point the depth
/// on the beat of each node on it, in `turn`, while `project_clock` runs free
/// of the step barrier; the node its clock's beat source names, as the graph
/// holds it now. `None`, telling nothing, while the clock runs behind the
/// barrier.
pub(crate) fn tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock(
    graph: &RwLock<Graph>,
    turn: &OneTellingOfThePlacesOnTheBeatAtATime,
    project_clock: &ProjectClock,
) -> Option<BeatSourceResolution> {
    turn.read_off_and_tell_while_the_clock_runs(
        project_clock,
        HowTheProjectsClockRuns::RunningFree,
        graph,
        |the_barriers_part, by_how_they_run| {
            let ThePlacesOnTheBeat {
                beat_inbound_links,
                depths,
            } = the_places_on_the_beat(the_barriers_part, &by_how_they_run);
            project_clock
                .frame_program_compile_point()
                .tell_the_depths_on_the_beat(depths);
            tell_the_reactive_nodes_their_beat_inbound_links(
                beat_inbound_links_to_tell_the_reactive_nodes(&by_how_they_run, beat_inbound_links),
                HowTheProjectsClockRuns::RunningFree,
            );
            the_barriers_part.beat_source.clone()
        },
    )
}

/// Where the nodes of the barrier's part of the graph stand on the beat.
struct ThePlacesOnTheBeat {
    /// Each reactive node's inbound links from nodes on the beat.
    beat_inbound_links: BTreeMap<String, Vec<String>>,
    /// Each node on the beat by its depth on it.
    depths: BTreeMap<String, u32>,
}

/// Where the nodes of `the_barriers_part` stand on the beat, by how they run
/// as `by_how_they_run` sorts them.
fn the_places_on_the_beat(
    the_barriers_part: &TheBarriersPartOfTheGraph,
    by_how_they_run: &TheBarriersNodesByHowTheyRun<'_>,
) -> ThePlacesOnTheBeat {
    let beat_inbound_links =
        by_how_they_run.beat_inbound_links_of_each_reactive_node(&the_barriers_part.links);
    let depths = depths_of_the_continuous_nodes_and_their_followers(
        &by_how_they_run.roots_of_the_beat,
        &beat_inbound_links,
        &the_barriers_part.links,
    );
    ThePlacesOnTheBeat {
        beat_inbound_links,
        depths,
    }
}

/// Note on `project_clock` the node its beat source names now, as `resolved`,
/// warning once each time it comes to name none whose frames can drive the beat.
fn note_the_node_the_beat_source_names(
    project_clock: &ProjectClock,
    resolved: BeatSourceResolution,
    resolved_before: &mut Option<BeatSourceResolution>,
) {
    if resolved_before.as_ref() == Some(&resolved) {
        return;
    }
    project_clock.note_the_node_its_beat_source_resolves_to(resolved.node_run_id());
    resolved.warn_when_it_drives_nothing();
    *resolved_before = Some(resolved);
}

/// The thread running the step barrier of one project, which on a clock that
/// runs free opens no step: it tells the reactive nodes their beat inbound
/// links and fails each node whose frame hangs on the GPU. Whatever the clock,
/// it has each completion value owed to a surface's readers signaled, and shuts
/// the project down once the GPU is lost. Every project of the runtime works on
/// the process's one GPU device, so each one's coordinator then does the same.
pub(crate) struct ProjectStepCoordinatorOfOneProject {
    stop_requested: crossbeam_channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for ProjectStepCoordinatorOfOneProject {
    fn drop(&mut self) {
        let _ = self.stop_requested.try_send(());
    }
}

impl ProjectStepCoordinatorOfOneProject {
    /// Start the step barrier of `project`, which runs `project_clock`.
    pub(crate) fn start(
        project: Weak<LoadedProjectInThisRuntime>,
        project_id: &str,
        project_clock: Arc<ProjectClock>,
        project_gpu: GpuContext,
    ) -> Result<Self> {
        let (stop_requested, stop_request_arrival) = crossbeam_channel::bounded::<()>(1);
        let thread = std::thread::Builder::new()
            .name(format!("project-steps-{project_id}"))
            .spawn(move || {
                run_the_step_barrier(
                    &project,
                    &project_clock,
                    &project_gpu,
                    &stop_request_arrival,
                )
            })
            .map_err(|spawn_failure| {
                Error::Runtime(format!(
                    "the step coordinator of the project `{project_id}` could not start: \
                     {spawn_failure}"
                ))
            })?;
        Ok(Self {
            stop_requested,
            thread: Some(thread),
        })
    }

    /// Stop opening steps and wait for the thread to end.
    pub(crate) fn stop(mut self) {
        let _ = self.stop_requested.try_send(());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the step coordinator thread panicked");
        }
    }
}

/// How the coordinator's watch over one open step ended.
enum OpenStepWatchOutcome {
    Closed,
    /// The clock left the barrier, or the step is no longer the one open.
    NoLongerOpen,
    StopTheCoordinator,
}

/// How opening a stepped project's next step ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NextStepOpening {
    Opened,
    /// The step asked after is no longer the one open.
    NotOpened,
    StopRequested,
    /// Reading the project's graphics frames failed, or one still ran past the
    /// longest a batch's submission may run: the GPU is taken for hung, and
    /// the project for failed, for the reason named.
    TheGpuFailed(String),
    /// The process's one GPU device is lost, for the reason named.
    TheGpuIsLost(String),
}

/// Why no step opens where reading the project's frames failed with
/// `gpu_failure`: the GPU is lost, or taken for hung.
fn no_step_opens_after(project_gpu: &GpuContext, gpu_failure: Error) -> NextStepOpening {
    match project_gpu.device().refuse_where_it_is_lost() {
        Err(lost) => NextStepOpening::TheGpuIsLost(lost.to_string()),
        Ok(()) => NextStepOpening::TheGpuFailed(gpu_failure.to_string()),
    }
}

/// Fail each node of the project that works on the GPU for `lost`, then ask for
/// the project's shutdown for it, which ends the waits of its helper
/// processes on what the lost GPU never signals.
fn shut_the_project_down_for_the_lost_gpu(project: &Weak<LoadedProjectInThisRuntime>, lost: &str) {
    let Some(project) = project.upgrade() else {
        return;
    };
    project.compiler.scope_reading(|graph| {
        for node in graph.traversal().v(()).iter() {
            if let Some(state) = node
                .get::<StateComponent>()
                .map(StateComponent::clone_inner)
                && (state.whether_it_works_on_the_gpu().load(Ordering::Relaxed)
                    || has_a_port_carrying_a_texture(node))
            {
                state.fail_for_the_lost_gpu(lost);
            }
        }
    });
    tracing::error!("the project is shut down: {lost}");
    project.ask_for_this_projects_shutdown(lost);
}

/// Whether `node` reads or writes a Texture, which its helper process may map
/// on the GPU without asking the engine for anything.
fn has_a_port_carrying_a_texture(node: &GraphNode) -> bool {
    node.ports
        .inputs
        .iter()
        .chain(&node.ports.outputs)
        .filter_map(|port| port.pin.as_ref())
        .any(|pin| matches!(pin.pin_type, PinType::Texture { .. }))
}

/// Open the step after `step_index` once no node of the project has its
/// budget of graphics frames still running on the GPU, as
/// [`wait_while_a_node_is_at_its_graphics_budget`] waits.
pub(crate) fn open_the_step_after_once_no_node_is_at_its_graphics_budget(
    project_clock: &ProjectClock,
    project_gpu: &GpuContext,
    step_index: u64,
    reads_the_budget_again_every: Duration,
    stop_request_arrival: &crossbeam_channel::Receiver<()>,
) -> NextStepOpening {
    if let Some(not_opened) = wait_while_a_node_is_at_its_graphics_budget(
        project_gpu,
        reads_the_budget_again_every,
        stop_request_arrival,
    ) {
        return not_opened;
    }
    if project_clock.open_the_step_after(step_index) {
        NextStepOpening::Opened
    } else {
        NextStepOpening::NotOpened
    }
}

/// Open the step a clock that has come to run behind the step barrier waits
/// on once no node of the project has its budget of graphics frames still
/// running on the GPU, as [`wait_while_a_node_is_at_its_graphics_budget`]
/// waits: a scaled clock that comes to run faster than real time does so with
/// frames already on the GPU.
pub(crate) fn open_the_waiting_step_once_no_node_is_at_its_graphics_budget(
    project_clock: &ProjectClock,
    project_gpu: &GpuContext,
    reads_the_budget_again_every: Duration,
    stop_request_arrival: &crossbeam_channel::Receiver<()>,
) -> NextStepOpening {
    if let Some(not_opened) = wait_while_a_node_is_at_its_graphics_budget(
        project_gpu,
        reads_the_budget_again_every,
        stop_request_arrival,
    ) {
        return not_opened;
    }
    match project_clock.open_the_waiting_step() {
        Some(_) => NextStepOpening::Opened,
        None => NextStepOpening::NotOpened,
    }
}

/// Wait while a node of the project has its budget of graphics frames still
/// running on the GPU, reading again as soon as a frame holding one there
/// completes, and every `reads_the_budget_again_every` on this thread, so no
/// frame of a project behind the step barrier is dropped and nothing else
/// waits on the GPU for it, and having each completion value owed signaled.
/// `None` once no node is at its budget; otherwise why no step may open.
fn wait_while_a_node_is_at_its_graphics_budget(
    project_gpu: &GpuContext,
    reads_the_budget_again_every: Duration,
    stop_request_arrival: &crossbeam_channel::Receiver<()>,
) -> Option<NextStepOpening> {
    loop {
        if let Err(lost) = project_gpu.device().signal_every_completion_value_owed() {
            return Some(NextStepOpening::TheGpuIsLost(lost.to_string()));
        }
        let submission_it_waits_for = match project_gpu
            .graphics_frames_in_flight_budget()
            .a_frame_holding_a_node_at_its_budget(project_gpu)
        {
            Ok(None) => return None,
            Ok(Some(frame)) => frame.submission,
            Err(gpu_failure) => {
                return Some(no_step_opens_after(project_gpu, gpu_failure));
            }
        };
        let wait_on_the_stop_request = match submission_it_waits_for {
            Some(submission) => {
                if let Err(gpu_failure) = project_gpu
                    .device()
                    .wait_for_every_queue_submission_in_snapshot(
                        &submission,
                        reads_the_budget_again_every,
                    )
                {
                    return Some(no_step_opens_after(project_gpu, gpu_failure));
                }
                Duration::ZERO
            }
            None => reads_the_budget_again_every,
        };
        if !matches!(
            stop_request_arrival.recv_timeout(wait_on_the_stop_request),
            Err(crossbeam_channel::RecvTimeoutError::Timeout)
        ) {
            return Some(NextStepOpening::StopRequested);
        }
    }
}

fn run_the_step_barrier(
    project: &Weak<LoadedProjectInThisRuntime>,
    project_clock: &ProjectClock,
    project_gpu: &GpuContext,
    stop_request_arrival: &crossbeam_channel::Receiver<()>,
) {
    let a_stop_was_requested = || {
        !matches!(
            stop_request_arrival.try_recv(),
            Err(crossbeam_channel::TryRecvError::Empty)
        )
    };
    let ask_for_the_projects_shutdown = |reason: &str| {
        if let Some(project) = project.upgrade() {
            project.ask_for_this_projects_shutdown(reason);
        }
    };
    let mut baselines = StepLedgerLinkBaselines::default();
    let mut waits_for_every_node_to_start = project_clock.runs_behind_the_step_barrier();
    let mut following_the_beat_source = FollowingTheBeatSource::default();
    let mut beat_inbound_links_last_told_at: Option<Instant> = None;
    let mut beat_source_resolved_before: Option<BeatSourceResolution> = None;

    loop {
        if a_stop_was_requested() {
            return;
        }
        let Some(project_now) = project.upgrade() else {
            return;
        };
        let Some(step_index) = project_clock.step_open_behind_the_barrier() else {
            let runs_free = !project_clock.runs_behind_the_step_barrier();
            if runs_free
                && beat_inbound_links_last_told_at.is_none_or(|last_told_at| {
                    last_told_at.elapsed() >= STEP_COORDINATOR_CLOCK_RECHECK
                })
                && project_now
                    .compiler
                    .the_turn_of_each_telling_of_the_places_on_the_beat()
                    .lets_the_step_coordinator_tell_on_a_free_clock()
            {
                if let Some(resolved) =
                    tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock(
                        project_now.compiler.graph_lock(),
                        project_now
                            .compiler
                            .the_turn_of_each_telling_of_the_places_on_the_beat(),
                        project_clock,
                    )
                {
                    note_the_node_the_beat_source_names(
                        project_clock,
                        resolved,
                        &mut beat_source_resolved_before,
                    );
                }
                beat_inbound_links_last_told_at = Some(Instant::now());
            }
            if let Err(lost) = project_gpu.device().signal_every_completion_value_owed() {
                shut_the_project_down_for_the_lost_gpu(project, &lost.to_string());
                return;
            }
            if runs_free {
                // No step opens behind the barrier to read the frames before.
                project_gpu
                    .graphics_frames_in_flight_budget()
                    .fail_each_node_with_a_frame_taken_for_hung(project_gpu);
            }
            let still_runs_free = if runs_free && project_clock.names_a_beat_source() {
                drop(project_now);
                following_the_beat_source
                    .follow_for_up_to(project_clock, STEP_COORDINATOR_CLOCK_RECHECK);
                !project_clock.runs_behind_the_step_barrier()
            } else {
                !project_clock
                    .wait_until_it_runs_behind_the_step_barrier(STEP_COORDINATOR_CLOCK_RECHECK)
            };
            if still_runs_free {
                waits_for_every_node_to_start = false;
                continue;
            }
            let Some(project_now) = project.upgrade() else {
                return;
            };
            let reading = project_now.step_ledger_reading();
            // Read after the ledger: a node the loss failed is no reason of its own.
            if let Err(lost) = project_gpu.device().refuse_where_it_is_lost() {
                shut_the_project_down_for_the_lost_gpu(project, &lost.to_string());
                return;
            }
            if let Some(failed_node) = reading.a_failed_node() {
                ask_for_the_projects_shutdown(&format!(
                    "the node `{failed_node}` failed before the project's next step opened"
                ));
                return;
            }
            let the_project_runs = !waits_for_every_node_to_start
                || project_now
                    .observable_graph_readiness()
                    .wait_until_every_node_has_finished_setup(STEP_COORDINATOR_START_RECHECK);
            if the_project_runs {
                tell_the_nodes_their_places_in_each_step(
                    project_now.compiler.graph_lock(),
                    project_now
                        .compiler
                        .the_turn_of_each_telling_of_the_places_on_the_beat(),
                    project_clock,
                );
                baselines.follow_the_links_in(&project_now.step_ledger_reading());
                drop(project_now);
                match open_the_waiting_step_once_no_node_is_at_its_graphics_budget(
                    project_clock,
                    project_gpu,
                    STEP_COORDINATOR_LEDGER_RECHECK,
                    stop_request_arrival,
                ) {
                    NextStepOpening::Opened => {
                        waits_for_every_node_to_start = false;
                        tracing::trace!("a waiting step opened");
                    }
                    NextStepOpening::NotOpened => {}
                    NextStepOpening::StopRequested => return,
                    NextStepOpening::TheGpuIsLost(lost) => {
                        shut_the_project_down_for_the_lost_gpu(project, &lost);
                        return;
                    }
                    NextStepOpening::TheGpuFailed(gpu_failure) => {
                        tracing::error!(
                            "the step coordinator stops: the project's graphics work failed on \
                             the GPU: {gpu_failure}"
                        );
                        ask_for_the_projects_shutdown(&format!(
                            "its graphics work failed on the GPU before a waiting step opened: \
                             {gpu_failure}"
                        ));
                        return;
                    }
                }
            }
            continue;
        };
        tell_the_nodes_their_places_in_each_step(
            project_now.compiler.graph_lock(),
            project_now
                .compiler
                .the_turn_of_each_telling_of_the_places_on_the_beat(),
            project_clock,
        );
        drop(project_now);

        match watch_the_open_step_until_it_closes(
            project,
            project_clock,
            project_gpu,
            step_index,
            &mut baselines,
            &a_stop_was_requested,
        ) {
            OpenStepWatchOutcome::StopTheCoordinator => return,
            OpenStepWatchOutcome::NoLongerOpen => continue,
            OpenStepWatchOutcome::Closed => {}
        }
        tracing::trace!("step {step_index} closed");

        if let Some(stop_after_steps) = project_clock.steps_its_spec_stops_after()
            && step_index.saturating_add(1) >= stop_after_steps
        {
            ask_for_the_projects_shutdown(&format!(
                "its stepped clock stops after {} steps",
                step_index.saturating_add(1)
            ));
            return;
        }

        loop {
            if project_clock.step_open_behind_the_barrier() != Some(step_index) {
                break;
            }
            let Some(opens_at_ns) =
                project_clock.machine_time_ns_the_step_opens(step_index.saturating_add(1))
            else {
                break;
            };
            let machine_ns_to_go = opens_at_ns.saturating_sub(MediaClock::now().as_nanos() as i64);
            if machine_ns_to_go <= 0 {
                break;
            }
            let wait =
                Duration::from_nanos(machine_ns_to_go as u64).min(STEP_COORDINATOR_CLOCK_RECHECK);
            if !matches!(
                stop_request_arrival.recv_timeout(wait),
                Err(crossbeam_channel::RecvTimeoutError::Timeout)
            ) {
                return;
            }
        }
        match open_the_step_after_once_no_node_is_at_its_graphics_budget(
            project_clock,
            project_gpu,
            step_index,
            STEP_COORDINATOR_LEDGER_RECHECK,
            stop_request_arrival,
        ) {
            NextStepOpening::Opened => {
                tracing::trace!("step {} opened", step_index.saturating_add(1));
            }
            NextStepOpening::NotOpened => {}
            NextStepOpening::StopRequested => return,
            NextStepOpening::TheGpuIsLost(lost) => {
                shut_the_project_down_for_the_lost_gpu(project, &lost);
                return;
            }
            NextStepOpening::TheGpuFailed(gpu_failure) => {
                tracing::error!(
                    "the step coordinator stops: the project's graphics work failed on the GPU: \
                     {gpu_failure}"
                );
                ask_for_the_projects_shutdown(&format!(
                    "its graphics work failed on the GPU before step {} opened: {gpu_failure}",
                    step_index.saturating_add(1)
                ));
                return;
            }
        }
    }
}

/// Read the ledger until step `step_index` closes on two equal readings in a
/// row, a node fails, or the step is no longer the one open, opening the
/// step's next wave each time two equal readings in a row let it open, and
/// having each completion value owed signaled, which a node may hold the step
/// open for.
fn watch_the_open_step_until_it_closes(
    project: &Weak<LoadedProjectInThisRuntime>,
    project_clock: &ProjectClock,
    project_gpu: &GpuContext,
    step_index: u64,
    baselines: &mut StepLedgerLinkBaselines,
    a_stop_was_requested: &impl Fn() -> bool,
) -> OpenStepWatchOutcome {
    let mut progress_notes_seen = 0;
    let mut wave_opened = 0;
    let mut previous_reading: Option<StepLedgerReading> = None;
    loop {
        if a_stop_was_requested() {
            return OpenStepWatchOutcome::StopTheCoordinator;
        }
        if project_clock.step_open_behind_the_barrier() != Some(step_index) {
            return OpenStepWatchOutcome::NoLongerOpen;
        }
        let Some(project_now) = project.upgrade() else {
            return OpenStepWatchOutcome::StopTheCoordinator;
        };
        let reading = project_now.step_ledger_reading();
        // Read after the ledger: a node the loss failed is no reason of its own.
        if let Err(lost) = project_gpu.device().signal_every_completion_value_owed() {
            shut_the_project_down_for_the_lost_gpu(project, &lost.to_string());
            return OpenStepWatchOutcome::StopTheCoordinator;
        }
        if let Some(failed_node) = reading.a_failed_node() {
            project_now.ask_for_this_projects_shutdown(&format!(
                "the node `{failed_node}` failed while step {step_index} was open"
            ));
            return OpenStepWatchOutcome::StopTheCoordinator;
        }
        drop(project_now);
        baselines.follow_the_links_in(&reading);
        project_clock
            .frame_program_compile_point()
            .compile_each_collection_the_rest_of_whose_members_finished_the_step(|node_run_id| {
                reading.has_finished_the_step(node_run_id, step_index)
            });
        let closes = reading.lets_the_step_close(step_index, baselines);
        let wave_to_open = (!closes)
            .then(|| reading.wave_that_may_open(step_index, baselines))
            .flatten()
            .filter(|wave| *wave > wave_opened);
        let settled = closes || wave_to_open.is_some();
        if settled && previous_reading.as_ref() == Some(&reading) {
            let Some(wave) = wave_to_open else {
                return OpenStepWatchOutcome::Closed;
            };
            if !project_clock.open_the_waves_of_the_step_to(step_index, wave) {
                return OpenStepWatchOutcome::NoLongerOpen;
            }
            wave_opened = wave;
            previous_reading = None;
            continue;
        }
        previous_reading = settled.then_some(reading);
        if !settled {
            progress_notes_seen = project_clock
                .wait_for_step_progress_after(progress_notes_seen, STEP_COORDINATOR_LEDGER_RECHECK);
        }
    }
}

#[cfg(test)]
mod tests;
