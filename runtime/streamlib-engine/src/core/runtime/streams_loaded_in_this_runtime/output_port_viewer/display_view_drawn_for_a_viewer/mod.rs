// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A viewer's read of a Texture port through a display and view of the project's OCIO config:
//! the runtime runs a display view linked from the port, which draws each frame through the
//! view as Output transform does, or hands it on unchanged where it names no colour space or is
//! already display colour, and the viewer reads the display view's output. The display view is
//! the viewer's: `graph` lists neither it nor its link, and it leaves the stream once the
//! viewer closes.

use std::sync::Arc;
use std::time::Duration;

use streamlib_node_schema::pin_type::PinType;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DisplayViewOfAViewer, ListColourSpacesToolResult,
};
use uuid::Uuid;

use super::{OutputPortViewerHeldOpen, ThePortAViewerReads, the_port_a_viewer_reads};
use crate::core::compiler::Compiler;
use crate::core::compiler::compiler_ops::display_view_of_a_viewer::{
    DISPLAY_VIEW_OF_A_VIEWER_DISPLAY_INPUT, DISPLAY_VIEW_OF_A_VIEWER_DISPLAYED_OUTPUT,
    DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE, DISPLAY_VIEW_OF_A_VIEWER_PICTURE_INPUT,
    DISPLAY_VIEW_OF_A_VIEWER_VIEW_INPUT,
};
use crate::core::compiler::compiler_ops::project_ocio_listed_in_the_projects_interpreter::list_a_projects_colour_config;
use crate::core::descriptors::NodeClassImportPath;
use crate::core::error::{Error, Result, WhyANodeOfAStreamIsNotRunning};
use crate::core::graph::{GraphNodeWithComponents, InputLinkPortRef, NodeRunId, StateComponent};
use crate::core::nodes::NodeSpec;
use crate::core::pubsub::{LoadedStreamIdentity, RuntimeEvent};
use crate::core::runtime::operations_runtime::mark_the_node_and_each_of_its_links_pending_deletion;
use crate::core::runtime::{LoadedStreamInThisRuntime, RuntimeOperations};

/// How long an open waits for the display view it added to run, its helper process started and
/// its node type described.
const A_DISPLAY_VIEW_RUNS_WITHIN: Duration = Duration::from_secs(30);

/// How often an open asks whether the display view it added runs.
const HOW_OFTEN_AN_OPEN_ASKS_WHETHER_ITS_DISPLAY_VIEW_RUNS: Duration = Duration::from_millis(50);

/// The display view a viewer reads, in the stream while the viewer stays open; dropped, it and
/// its link are taken out of the stream, compiled out by the stream's graph change listener.
pub(super) struct DisplayViewDrawnForAViewer {
    compiler: Arc<Compiler>,
    stream: LoadedStreamIdentity,
    node_run_id: NodeRunId,
}

impl Drop for DisplayViewDrawnForAViewer {
    fn drop(&mut self) {
        let taken_out = self.compiler.scope(|graph, tx| {
            graph
                .traversal()
                .v(&self.node_run_id)
                .first()
                .is_some_and(|node| node.stands())
                && mark_the_node_and_each_of_its_links_pending_deletion(
                    graph,
                    tx,
                    &self.node_run_id,
                )
                .is_ok()
        });
        if taken_out {
            self.stream
                .publish_on_this_streams_topic(RuntimeEvent::RuntimeDidRemoveNode {
                    node_run_id: self.node_run_id.clone(),
                });
            self.stream
                .publish_on_this_streams_topic(RuntimeEvent::GraphDidChange);
        }
    }
}

impl OutputPortViewerHeldOpen {
    /// This viewer, of the output of `display_view_drawn`, as a viewer of `viewed`'s port
    /// `port_name`, the node the open named by `node_id`, through `display_view`.
    fn taken_through(
        mut self,
        display_view_drawn: DisplayViewDrawnForAViewer,
        (node_id, port_name, viewed): (String, String, ThePortAViewerReads),
        display_view: DisplayViewOfAViewer,
    ) -> Self {
        self.hand_off.node_id = node_id;
        self.hand_off.port = port_name;
        self.hand_off.node_name = viewed.node_name;
        self.hand_off.display_view = Some(display_view);
        self._display_view_drawn_for_this_viewer = Some(display_view_drawn);
        self
    }
}

impl LoadedStreamInThisRuntime {
    /// Hold Texture output `port_name` of the node whose UUID is `node_id` open for a viewer that
    /// reads each of its frames through `view` onto `display` of the project's OCIO config, as an
    /// Output transform node on the port hands it on, or as written where the frame names no
    /// colour space or is already display colour. The runtime runs a display view linked from
    /// the port for the viewer, which neither `graph` nor the stream's document holds, and the
    /// answer says how to subscribe to its output. Refused as a viewer of the port is, for a port
    /// carrying no Texture, a display or view the config does not hold, and a display view that
    /// does not run.
    pub(crate) async fn open_a_viewer_through_a_display_view_holding_its_channel(
        &self,
        node_id: &str,
        port_name: &str,
        process_id_of_the_viewer: Option<u32>,
        (display, view): (String, String),
    ) -> Result<OutputPortViewerHeldOpen> {
        let viewed = self
            .the_texture_port_a_display_view_reads(node_id, port_name)
            .await?;
        let colour_space = self
            .the_colour_space_the_view_writes(&display, &view)
            .await?;
        let display_view_drawn = self
            .run_a_display_view_from(&viewed, (&display, &view))
            .await?;
        let display_view_node_uuid = self
            .once_the_display_view_runs(&display_view_drawn.node_run_id)
            .await;
        let viewer_of_the_display_view = match display_view_node_uuid {
            Ok(display_view_node_uuid) => {
                self.open_a_viewer_of_an_output_port_holding_its_channel(
                    &display_view_node_uuid.to_string(),
                    DISPLAY_VIEW_OF_A_VIEWER_DISPLAYED_OUTPUT,
                    process_id_of_the_viewer,
                )
                .await
            }
            Err(refusal) => Err(refusal),
        };
        match viewer_of_the_display_view {
            Ok(viewer_held_open) => Ok(viewer_held_open.taken_through(
                display_view_drawn,
                (node_id.to_string(), port_name.to_string(), viewed),
                DisplayViewOfAViewer {
                    display,
                    view,
                    colour_space,
                },
            )),
            Err(refusal) => {
                drop(display_view_drawn);
                Err(refusal)
            }
        }
    }

    /// The running port a display view of output `port_name` of the node `node_id` reads,
    /// refused as a viewer of it is, and for a port carrying no Texture.
    async fn the_texture_port_a_display_view_reads(
        &self,
        node_id: &str,
        port_name: &str,
    ) -> Result<ThePortAViewerReads> {
        let running_port_a_fragments_output_reads =
            self.the_running_port_a_fragments_output_reads(node_id, port_name)?;
        let why_a_node_that_has_not_failed_does_not_run =
            self.why_a_node_of_this_stream_that_has_not_failed_does_not_run();
        let compiler = Arc::clone(&self.compiler);
        let stream_id = self.stream_id().to_string();
        let (node_id, port_name) = (node_id.to_string(), port_name.to_string());
        let viewed = tokio::task::spawn_blocking(
            crate::core::logging::carrying_this_threads_project_log_route_entry(move || {
                compiler.scope_reading(|graph| -> Result<ThePortAViewerReads> {
                    let viewed = the_port_a_viewer_reads(
                        graph,
                        &stream_id,
                        (&node_id, &port_name),
                        running_port_a_fragments_output_reads.as_ref(),
                        why_a_node_that_has_not_failed_does_not_run,
                    )?;
                    refuse_a_display_view_of_a_port_carrying_no_texture(
                        &stream_id,
                        (&node_id, &port_name),
                        &viewed,
                    )?;
                    Ok(viewed)
                })
            }),
        )
        .await
        .map_err(|join_failure| {
            Error::Runtime(format!(
                "a display view's read of its port failed to join: {join_failure}"
            ))
        })??;
        Ok(viewed)
    }

    /// The colour space `view` onto `display` writes in the project's OCIO config, refused,
    /// naming what the config holds, for a display or view it does not hold.
    async fn the_colour_space_the_view_writes(&self, display: &str, view: &str) -> Result<String> {
        let project_directory = self.project_directory().to_path_buf();
        let listing =
            tokio::task::spawn_blocking(move || list_a_projects_colour_config(&project_directory))
                .await
                .map_err(|join_failure| {
                    Error::Runtime(format!(
                        "the colour config listing of a display view failed to join: \
                         {join_failure}"
                    ))
                })??;
        the_colour_space_a_listed_view_writes(&listing, display, view)
    }

    /// Run a display view of `display_view`, `(display, view)`, linked from `viewed`'s port, in
    /// one commit; refused, leaving the stream as it was, when either is refused.
    async fn run_a_display_view_from(
        &self,
        viewed: &ThePortAViewerReads,
        (display, view): (&str, &str),
    ) -> Result<DisplayViewDrawnForAViewer> {
        let node_type = NodeClassImportPath::new(DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE)
            .map_err(|refusal| Error::Configuration(refusal.to_string()))?;
        let spec = NodeSpec::new(
            node_type,
            serde_json::json!({
                DISPLAY_VIEW_OF_A_VIEWER_DISPLAY_INPUT: display,
                DISPLAY_VIEW_OF_A_VIEWER_VIEW_INPUT: view,
            }),
        )
        .with_node_uuid(Uuid::new_v4());
        let added = self.add_node_async(spec).await?;
        let display_view_drawn = DisplayViewDrawnForAViewer {
            compiler: Arc::clone(&self.compiler),
            stream: self.loaded_stream_identity().clone(),
            node_run_id: added.node_run_id,
        };
        self.connect_async(
            viewed.source.clone(),
            InputLinkPortRef::new(
                display_view_drawn.node_run_id.clone(),
                DISPLAY_VIEW_OF_A_VIEWER_PICTURE_INPUT,
            ),
        )
        .await?;
        Ok(display_view_drawn)
    }

    /// The UUID of the display view `node_run_id` once it runs; refused with why when it fails,
    /// leaves the stream, or does not run within [`A_DISPLAY_VIEW_RUNS_WITHIN`].
    async fn once_the_display_view_runs(&self, node_run_id: &NodeRunId) -> Result<Uuid> {
        let gave_up_at = tokio::time::Instant::now() + A_DISPLAY_VIEW_RUNS_WITHIN;
        loop {
            let state = self.compiler.scope_reading(|graph| {
                graph.traversal().v(node_run_id).first().map(|node| {
                    let failed_because = node
                        .get::<StateComponent>()
                        .and_then(|state| state.clone_inner().failure_reason());
                    (node.node_uuid, node.runs_its_node(), failed_because)
                })
            });
            match state {
                None => {
                    return Err(Error::Runtime(
                        "the display view a viewer was to read left the stream as it started"
                            .to_string(),
                    ));
                }
                Some((_, _, Some(failed_because))) => {
                    return Err(Error::NodeOfAStreamIsNotRunning {
                        not_running_because: WhyANodeOfAStreamIsNotRunning::NodeFailed,
                        runtime_words: format!(
                            "the display view a viewer was to read failed: {failed_because}"
                        ),
                    });
                }
                Some((node_uuid, true, None)) => return Ok(node_uuid),
                Some((_, false, None)) if tokio::time::Instant::now() >= gave_up_at => {
                    return Err(Error::NodeOfAStreamIsNotRunning {
                        not_running_because: WhyANodeOfAStreamIsNotRunning::Preparing,
                        runtime_words: format!(
                            "the display view a viewer was to read did not run within {}s",
                            A_DISPLAY_VIEW_RUNS_WITHIN.as_secs()
                        ),
                    });
                }
                Some((_, false, None)) => {
                    tokio::time::sleep(HOW_OFTEN_AN_OPEN_ASKS_WHETHER_ITS_DISPLAY_VIEW_RUNS).await
                }
            }
        }
    }
}

/// Refuse a display view of output `port_name` of the node `node_id`, in the stream
/// `stream_id`, when `viewed` carries no Texture: a display view draws pictures.
fn refuse_a_display_view_of_a_port_carrying_no_texture(
    stream_id: &str,
    (node_id, port_name): (&str, &str),
    viewed: &ThePortAViewerReads,
) -> Result<()> {
    match &viewed.pin_type {
        Some(PinType::Texture { .. }) => Ok(()),
        carried => Err(Error::Link(format!(
            "port `{port_name}` of node `{node_id}` ({}) of the stream `{stream_id}` is viewed \
             through no display view: it carries {}, and a display view draws a Texture. To fix: \
             open the viewer with no `display_view`",
            viewed.node_name,
            carried.as_ref().map_or_else(
                || "no pin type".to_string(),
                |pin_type| format!("a {pin_type}")
            ),
        ))),
    }
}

/// The colour space `view` onto `display` writes, as `listing` lists the config; refused,
/// naming what the config holds, for a display or view it does not hold.
pub(super) fn the_colour_space_a_listed_view_writes(
    listing: &ListColourSpacesToolResult,
    display: &str,
    view: &str,
) -> Result<String> {
    let Some(listed_display) = listing
        .displays
        .iter()
        .find(|listed| listed.name == display)
    else {
        return Err(Error::Configuration(format!(
            "the OCIO config {} has no display {display:?}; it has {}",
            listing.ocio,
            listing
                .displays
                .iter()
                .map(|listed| format!("{:?}", listed.name))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    };
    if !listed_display.views.iter().any(|listed| listed == view) {
        return Err(Error::Configuration(format!(
            "the display {display:?} of the OCIO config {} has no view {view:?}; it has {}",
            listing.ocio,
            listed_display
                .views
                .iter()
                .map(|listed| format!("{listed:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    listed_display
        .colour_space_of_each_view
        .get(view)
        .cloned()
        .ok_or_else(|| {
            Error::Configuration(format!(
                "the listing of the OCIO config {} names no colour space the view {view:?} onto \
                 {display:?} writes: the project's tatolab-stream predates it",
                listing.ocio
            ))
        })
}

#[cfg(test)]
mod tests;
