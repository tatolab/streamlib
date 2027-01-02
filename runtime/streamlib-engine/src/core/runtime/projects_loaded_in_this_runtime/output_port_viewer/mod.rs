// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A viewer's read of any output port on the machine: the runtime holds the
//! port's channel open and hands the viewer what it needs to subscribe to the
//! channel's reserved slot from its own process, reading the latest message
//! the port's node wrote without changing the comp's graph.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use streamlib_node_schema::pin_type::PinType;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DisplayViewOfAViewer, OutputPortViewerReads,
};

use crate::core::PortDirection;
use crate::core::compiler::compiler_ops::{
    SourceSideHeldOpenForAReaderOnTheReservedSlot,
    open_the_source_side_for_a_reader_on_the_reserved_slot,
};
use crate::core::compiler::write_the_graph_between_the_runs_of;
use crate::core::error::{Error, Result, WhyANodeOfAProjectIsNotRunning};
use crate::core::graph::graph_fragment_flattening::WhatAnOutputOfAFragmentReads;
use crate::core::graph::{
    Graph, GraphNode, OutputLinkPortRef, names_listed_for_a_refusal, node_named_or_refused,
    port_names_listed_for_a_refusal, the_bundle_frame_type_an_output_may_carry,
    the_pin_a_port_resolves_to,
};
use crate::core::json_schema::LinkPortRefOutput;
use crate::core::nodes::{OutOfProcessLinkWireOutcome, OutOfProcessLinkWireReply};
use crate::core::runtime::projects_loaded_in_this_runtime::node_of_a_project_not_running::the_refusal_of_a_reach_for_a_node_not_running;
use crate::core::runtime::{LoadedProjectInThisRuntime, RuntimeStatus};

mod display_view_drawn_for_a_viewer;
use display_view_drawn_for_a_viewer::DisplayViewDrawnForAViewer;

mod shader_node_image_read_by_a_viewer;
use shader_node_image_read_by_a_viewer::ShaderNodeImageReadByAViewer;

/// How long an open waits for a helper process to open the port it runs.
const A_HELPER_SOURCE_OPENS_ITS_PORT_WITHIN: Duration = Duration::from_secs(10);

/// How often an open asks whether a helper source has answered.
const HOW_OFTEN_AN_OPEN_ASKS_FOR_A_HELPERS_ANSWER: Duration = Duration::from_millis(10);

/// Whether the source of a viewed port has opened its end of the channel.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SourceWiringOfAViewedOutputPort {
    /// The source publishes on the channel.
    Wired,
    /// The source's helper process has not yet said whether it opened its port.
    AwaitingItsHelpersAnswer,
    /// The source's helper process could not open its port, and said why.
    RefusedByItsHelper { reason: String },
}

/// What a helper source's answer, or its absence for a source with nothing to
/// answer, says of the port's wiring.
fn the_source_wiring_its_answer_says(
    wire_reply: Option<&OutOfProcessLinkWireReply>,
) -> SourceWiringOfAViewedOutputPort {
    let Some(wire_reply) = wire_reply else {
        return SourceWiringOfAViewedOutputPort::Wired;
    };
    match wire_reply.the_far_sides_answer() {
        None => SourceWiringOfAViewedOutputPort::AwaitingItsHelpersAnswer,
        Some(OutOfProcessLinkWireOutcome::OpenedByTheFarSide) => {
            SourceWiringOfAViewedOutputPort::Wired
        }
        Some(OutOfProcessLinkWireOutcome::RefusedByTheFarSide { reason }) => {
            SourceWiringOfAViewedOutputPort::RefusedByItsHelper { reason }
        }
    }
}

/// What a viewer needs to read an output port's channel from its own process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputPortViewerChannelHandOff {
    /// The id of the project the port belongs to.
    pub project: String,
    /// The UUID of the node the port belongs to, as the project's graph lists it under `id`.
    pub node_id: String,
    /// The name of the node the port belongs to: its label, not its identity.
    pub node_name: String,
    /// The port's name.
    pub port: String,
    /// The root of the iceoryx2 domain the channel lives in.
    pub iceoryx2_domain_root: PathBuf,
    /// The channel's iceoryx2 service name.
    pub channel_service_name: String,
    /// The iceoryx2 notify service the port's node notifies on each write,
    /// whose one listener the viewer takes.
    pub wake_service_name: String,
    /// The pin type the port carries, resolved as `graph` serves it; `None` for a port with
    /// none.
    pub pin_type: Option<PinType>,
    /// Which of the port's messages the viewer reads: every one for an Audio port and an
    /// untyped Channels port, so a viewer can play its sound, the latest for any other.
    pub viewer_reads: OutputPortViewerReads,
    /// Where the viewer imports an Image frame's surface, as a helper process
    /// does: the surface-sharing socket's path on Linux and pipe's on
    /// Windows, the surface-sharing Mach service's name on macOS. `None` on
    /// macOS when no viewer process was admitted, which leaves the viewer
    /// nothing it may connect to.
    pub surface_share_address: Option<String>,
    /// The display and view the viewer's frames are taken through; `None` for a viewer of the
    /// port's messages as written.
    pub display_view: Option<DisplayViewOfAViewer>,
}

/// What lets a viewer's process import an Image frame's surface while the
/// viewer stays open.
struct SurfaceShareAccessOfAViewer {
    surface_share_address: Option<String>,
    #[cfg(target_os = "macos")]
    _admission_of_the_viewer_process:
        Option<crate::apple::surface_share::SurfaceShareHelperProcessAdmission>,
}

impl SurfaceShareAccessOfAViewer {
    /// The access process `process_id_of_the_viewer` gets: on Linux and
    /// Windows, the socket or pipe already open to this user alone; on macOS, the
    /// Mach service once the process is admitted, refused unless it is a
    /// running process of this user.
    fn granted_to(
        engine_resources: &crate::core::runtime::runtime::EngineResourcesSharedByEveryProject,
        process_id_of_the_viewer: Option<u32>,
    ) -> Result<Self> {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let _ = process_id_of_the_viewer;
            Ok(Self {
                surface_share_address: Some(engine_resources.surface_share_address()),
            })
        }
        #[cfg(target_os = "macos")]
        {
            let Some(viewer_process_id) = process_id_of_the_viewer else {
                return Ok(Self {
                    surface_share_address: None,
                    _admission_of_the_viewer_process: None,
                });
            };
            let admission = crate::apple::surface_share::admit_a_viewer_process(
                &engine_resources.surface_share_mach_service_rendezvous,
                viewer_process_id,
            )?;
            Ok(Self {
                surface_share_address: Some(engine_resources.surface_share_address()),
                _admission_of_the_viewer_process: Some(admission),
            })
        }
    }
}

/// A viewer's read of one output port, held open by the runtime: the port's
/// channel and its source's side stay open until this drops, and a shader node it reads stays
/// out of any other node's island until then.
pub struct OutputPortViewerHeldOpen {
    hand_off: OutputPortViewerChannelHandOff,
    source_side: SourceSideHeldOpenForAReaderOnTheReservedSlot,
    _surface_share_access_of_the_viewer: SurfaceShareAccessOfAViewer,
    /// Dropped after the channel closes, so the node fuses again only once nothing reads it.
    _shader_node_image_read_by_this_viewer: Option<ShaderNodeImageReadByAViewer>,
    /// The display view the viewer reads, taken out of the project once its channel closes.
    _display_view_drawn_for_this_viewer: Option<DisplayViewDrawnForAViewer>,
}

impl std::fmt::Debug for OutputPortViewerHeldOpen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutputPortViewerHeldOpen")
            .field("hand_off", &self.hand_off)
            .finish_non_exhaustive()
    }
}

impl OutputPortViewerHeldOpen {
    /// What the viewer subscribes with.
    pub fn hand_off(&self) -> &OutputPortViewerChannelHandOff {
        &self.hand_off
    }

    fn source_wiring(&self) -> SourceWiringOfAViewedOutputPort {
        the_source_wiring_its_answer_says(
            self.source_side
                .wire_reply_awaited_from_the_source
                .as_deref(),
        )
    }
}

impl LoadedProjectInThisRuntime {
    /// Hold output port `port_name` of the node whose UUID is `node_id`, as the comp's graph
    /// lists it under `id`, open for a viewer and
    /// say how to subscribe to its channel's reserved slot. The graph is not
    /// changed, save that a shader node fused into another's island leaves it while the viewer
    /// stays open, so it writes its Image. Answers once the port's source has opened its end of
    /// the channel, and refused while the node does not run or when its helper
    /// process could not open the port. On macOS, process
    /// `process_id_of_the_viewer` may open new connections to the
    /// surface-sharing service while the viewer stays open, and is refused
    /// unless it is a running process of this user.
    pub(crate) async fn open_a_viewer_of_an_output_port_holding_its_channel(
        &self,
        node_id: &str,
        port_name: &str,
        process_id_of_the_viewer: Option<u32>,
    ) -> Result<OutputPortViewerHeldOpen> {
        let engine_resources = self.engine_resources_shared_by_every_project();
        let surface_share_access_of_the_viewer =
            SurfaceShareAccessOfAViewer::granted_to(engine_resources, process_id_of_the_viewer)?;
        let iceoryx2_node = engine_resources.iceoryx2_node.clone();
        let iceoryx2_domain_root = engine_resources.runtime_directory.iceoryx2_domain_root();
        let compiler = Arc::clone(&self.compiler);
        let project_id = self.project_id().to_string();
        let node_id = node_id.to_string();
        let port_name = port_name.to_string();
        let why_a_node_that_has_not_failed_does_not_run =
            self.why_a_node_of_this_project_that_has_not_failed_does_not_run();
        let runtime_ctx_while_it_plays = if *self.status.lock() == RuntimeStatus::Started {
            self.runtime_context.lock().clone()
        } else {
            None
        };
        let project_identity = self.loaded_project_identity().clone();
        let running_port_a_fragments_output_reads =
            self.the_running_port_a_fragments_output_reads(&node_id, &port_name)?;
        let viewer_held_open = tokio::task::spawn_blocking(
            crate::core::logging::carrying_this_threads_project_log_route_entry(move || {
                let shader_node_image_read_by_this_viewer = match &runtime_ctx_while_it_plays {
                    Some(runtime_ctx) => {
                        let running_node_id = compiler.scope_reading(|graph| {
                            match &running_port_a_fragments_output_reads {
                                Some((_, running_port)) => {
                                    node_named_or_refused(graph, &project_id, &running_port.node)
                                }
                                None => the_node_with_the_id(graph, &project_id, &node_id),
                            }
                            .map(|node| node.id.clone())
                        })?;
                        ShaderNodeImageReadByAViewer::began(
                            &compiler,
                            &project_identity,
                            runtime_ctx,
                            &running_node_id,
                        )?
                    }
                    None => None,
                };
                let viewed_in = |graph: &Graph| {
                    the_port_a_viewer_reads(
                        graph,
                        &project_id,
                        (&node_id, &port_name),
                        running_port_a_fragments_output_reads.as_ref(),
                        why_a_node_that_has_not_failed_does_not_run,
                    )
                };
                let (node_name, pin_type, viewer_reads, source_side) = {
                    let mut graph =
                        write_the_graph_between_the_runs_of(compiler.graph_lock(), |graph| {
                            viewed_in(graph)
                                .map(|viewed| viewed.source.node_run_id().clone())
                                .into_iter()
                                .collect()
                        });
                    let viewed = viewed_in(&graph)?;
                    let viewer_reads = what_a_viewer_of_the_port_reads(viewed.pin_type.as_ref());
                    let source_side = open_the_source_side_for_a_reader_on_the_reserved_slot(
                        &mut graph,
                        &viewed.source,
                        &iceoryx2_node,
                    )?;
                    (viewed.node_name, viewed.pin_type, viewer_reads, source_side)
                };
                Ok::<_, Error>(OutputPortViewerHeldOpen {
                    hand_off: OutputPortViewerChannelHandOff {
                        project: project_id,
                        node_id,
                        node_name,
                        port: port_name,
                        iceoryx2_domain_root,
                        channel_service_name: source_side.channel_service_name.clone(),
                        wake_service_name: source_side.wake_service_name.clone(),
                        pin_type,
                        viewer_reads,
                        surface_share_address: surface_share_access_of_the_viewer
                            .surface_share_address
                            .clone(),
                        display_view: None,
                    },
                    source_side,
                    _surface_share_access_of_the_viewer: surface_share_access_of_the_viewer,
                    _shader_node_image_read_by_this_viewer: shader_node_image_read_by_this_viewer,
                    _display_view_drawn_for_this_viewer: None,
                })
            }),
        )
        .await
        .map_err(|join_failure| {
            Error::Runtime(format!(
                "a viewer's open of a port failed to join: {join_failure}"
            ))
        })??;
        Self::once_its_source_opened_its_end(viewer_held_open).await
    }

    async fn once_its_source_opened_its_end(
        viewer_held_open: OutputPortViewerHeldOpen,
    ) -> Result<OutputPortViewerHeldOpen> {
        let gave_up_at = tokio::time::Instant::now() + A_HELPER_SOURCE_OPENS_ITS_PORT_WITHIN;
        let refusal = loop {
            match viewer_held_open.source_wiring() {
                SourceWiringOfAViewedOutputPort::Wired => return Ok(viewer_held_open),
                SourceWiringOfAViewedOutputPort::RefusedByItsHelper { reason } => {
                    break format!("its helper process could not open the port: {reason}");
                }
                SourceWiringOfAViewedOutputPort::AwaitingItsHelpersAnswer
                    if tokio::time::Instant::now() >= gave_up_at =>
                {
                    break format!(
                        "its helper process did not open the port within {}s",
                        A_HELPER_SOURCE_OPENS_ITS_PORT_WITHIN.as_secs()
                    );
                }
                SourceWiringOfAViewedOutputPort::AwaitingItsHelpersAnswer => {
                    tokio::time::sleep(HOW_OFTEN_AN_OPEN_ASKS_FOR_A_HELPERS_ANSWER).await
                }
            }
        };
        let hand_off = viewer_held_open.hand_off.clone();
        tokio::task::spawn_blocking(move || drop(viewer_held_open))
            .await
            .map_err(|join_failure| {
                Error::Runtime(format!(
                    "a refused viewer's release failed to join: {join_failure}"
                ))
            })?;
        Err(Error::Link(format!(
            "port `{}` of node `{}` ({}) of the project `{}` opens no viewer: {refusal}",
            hand_off.port, hand_off.node_id, hand_off.node_name, hand_off.project
        )))
    }
}

impl LoadedProjectInThisRuntime {
    /// The fragment's path of names and the running port its output `port_name` reads, where
    /// `node_id` names a fragment as drawn; `None` for a node the graph runs itself. Refused for
    /// an output the fragment does not declare.
    fn the_running_port_a_fragments_output_reads(
        &self,
        node_id: &str,
        port_name: &str,
    ) -> Result<Option<(String, LinkPortRefOutput)>> {
        let what_a_fragments_output_reads = self
            .graph_only_nodes_as_drawn
            .lock()
            .fragments_as_drawn
            .what_an_output_of_a_fragment_reads(node_id, port_name)
            .transpose()?;
        match what_a_fragments_output_reads {
            None => Ok(None),
            Some(WhatAnOutputOfAFragmentReads::TheRunningPort {
                fragment_path_of_names,
                running_port,
            }) => Ok(Some((fragment_path_of_names, running_port))),
            Some(WhatAnOutputOfAFragmentReads::NothingItDeclares {
                fragment_path_of_names,
                outputs_it_declares,
            }) => Err(Error::NodeInACompHasNoOutputPortNamed {
                project: self.project_id().to_string(),
                node: fragment_path_of_names,
                port: port_name.to_string(),
                output_ports_the_node_has: port_names_listed_for_a_refusal(
                    outputs_it_declares.iter().map(String::as_str),
                ),
            }),
        }
    }
}

/// The running port a viewer reads, as [`the_port_a_viewer_reads`] finds it.
struct ThePortAViewerReads {
    /// The port, on the node the graph runs.
    source: OutputLinkPortRef,
    /// The name of the node the viewer named: a fragment's path of names, or the node's label.
    node_name: String,
    /// The pin type the port carries, as `graph` serves it; `None` for a port with none.
    pin_type: Option<PinType>,
}

/// The running port output `port_name` of the node `node_id` names in `graph`, of the comp
/// `project_id`: the port `running_port_a_fragments_output_reads` names where `node_id` is a
/// fragment. Refused for a node the project does not hold, a port it does not have or does not
/// run, and a port carrying Bundle frames.
fn the_port_a_viewer_reads(
    graph: &Graph,
    project_id: &str,
    (node_id, port_name): (&str, &str),
    running_port_a_fragments_output_reads: Option<&(String, LinkPortRefOutput)>,
    why_a_node_that_has_not_failed_does_not_run: WhyANodeOfAProjectIsNotRunning,
) -> Result<ThePortAViewerReads> {
    let (node, running_port, node_name) = match running_port_a_fragments_output_reads {
        Some((fragment_path_of_names, running_port)) => (
            node_named_or_refused(graph, project_id, &running_port.node)?,
            running_port.port.as_str(),
            Some(fragment_path_of_names.clone()),
        ),
        None => (
            the_node_with_the_id(graph, project_id, node_id)?,
            port_name,
            None,
        ),
    };
    refuse_a_viewer_of_a_port_the_node_does_not_run_or_have(
        project_id,
        node,
        running_port,
        why_a_node_that_has_not_failed_does_not_run,
    )?;
    refuse_a_viewer_of_a_port_writing_bundle_frames(graph, project_id, node, running_port)?;
    Ok(ThePortAViewerReads {
        source: OutputLinkPortRef::new(node.id.clone(), running_port),
        node_name: node_name.unwrap_or_else(|| node.display_name.clone()),
        pin_type: the_pin_type_of_an_output(graph, node, running_port),
    })
}

/// The node of the comp's graph whose UUID is `node_id`, refused listing the nodes it holds
/// when there is none.
fn the_node_with_the_id<'graph>(
    graph: &'graph Graph,
    project_id: &str,
    node_id: &str,
) -> Result<&'graph GraphNode> {
    let Some(node) = graph
        .traversal()
        .v(())
        .iter()
        .find(|node| node.node_uuid.to_string() == node_id)
    else {
        return Err(Error::NodeNotFound(format!(
            "no node in the project `{project_id}` has the id `{node_id}`. The comp \
             `{project_id}` holds: {}",
            names_listed_for_a_refusal(
                graph
                    .traversal()
                    .v(())
                    .iter()
                    .map(|node| format!("`{}` ({})", node.node_uuid, node.display_name)),
                "no node",
            )
        )));
    };
    Ok(node)
}

/// Refuse a viewer of output `port_name` of `node`, in the project `project_id`, when the node
/// has no such output or does not run; a node that does not run is refused for its failure,
/// or else for `why_a_node_that_has_not_failed_does_not_run`.
fn refuse_a_viewer_of_a_port_the_node_does_not_run_or_have(
    project_id: &str,
    node: &GraphNode,
    port_name: &str,
    why_a_node_that_has_not_failed_does_not_run: WhyANodeOfAProjectIsNotRunning,
) -> Result<()> {
    if !node.has_output(port_name) {
        return Err(Error::NodeInACompHasNoOutputPortNamed {
            project: project_id.to_string(),
            node: node.display_name.clone(),
            port: port_name.to_string(),
            output_ports_the_node_has: port_names_listed_for_a_refusal(
                node.ports.outputs.iter().map(|output| output.name.as_str()),
            ),
        });
    }
    if !node.runs_its_node() {
        return Err(the_refusal_of_a_reach_for_a_node_not_running(
            node,
            why_a_node_that_has_not_failed_does_not_run,
            format!(
                "node `{}` ({}) of the project `{project_id}` is not running, so its port \
                 `{port_name}` writes nothing yet",
                node.node_uuid, node.display_name,
            ),
        ));
    }
    Ok(())
}

/// Refuse a viewer of output `port_name` of `node`, in the project `project_id`, when the port
/// carries, or may carry as one of its alternatives, a bundle or a List holding a Texture, Audio
/// or an encoded unit: its messages travel as
/// Bundle frames, and a viewer reads only a message of one kind. The refusal names each member
/// that makes it one. A Texture output on its own wire is viewed as before.
fn refuse_a_viewer_of_a_port_writing_bundle_frames(
    graph: &Graph,
    project_id: &str,
    node: &GraphNode,
    port_name: &str,
) -> Result<()> {
    let Some(port) = node.output_port(port_name) else {
        return Ok(());
    };
    let Some(pin_type) = the_bundle_frame_type_an_output_may_carry(graph, node, port) else {
        return Ok(());
    };
    let heavy_members = pin_type
        .its_heavy_members_in_words()
        .expect("a type traveling as Bundle frames holds a heavy member");
    Err(Error::Link(format!(
        "port `{port_name}` of node `{}` ({}) of the project `{project_id}` opens no viewer: it \
         may carry a {pin_type}, and {heavy_members}, so its messages travel as Bundle frames, \
         which a viewer does not read. To fix: view the port that writes each heavy member on \
         its own",
        node.node_uuid, node.display_name,
    )))
}

/// The pin type output `port_name` of `node` carries in `graph`, as `graph` serves it; `None`
/// for a port with none.
fn the_pin_type_of_an_output(graph: &Graph, node: &GraphNode, port_name: &str) -> Option<PinType> {
    let port = node.output_port(port_name)?;
    the_pin_a_port_resolves_to(graph, node, port, PortDirection::Output).map(|pin| pin.pin_type)
}

/// What a viewer of an output port carrying `pin_type` reads: every message for an Audio port,
/// the latest for a port of any other type, or of one its graph has not settled.
fn what_a_viewer_of_the_port_reads(pin_type: Option<&PinType>) -> OutputPortViewerReads {
    match pin_type {
        Some(PinType::Audio {}) => OutputPortViewerReads::EveryMessage,
        _ => OutputPortViewerReads::LatestMessage,
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
mod rgba16_float_frame_viewer_tests;

#[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
mod a_reader_in_its_own_process_tests;
