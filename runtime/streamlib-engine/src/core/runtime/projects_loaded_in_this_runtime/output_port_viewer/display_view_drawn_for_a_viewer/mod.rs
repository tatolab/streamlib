// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A viewer's read of a Texture port through a display and view of the project's OCIO config:
//! the runtime runs a display view linked from the port, which draws each frame through the
//! view as Output transform does, or hands it on unchanged where it names no color space or is
//! already display color, and the viewer reads the display view's output. The display view is
//! the viewer's: `graph` lists neither it nor its link, and it leaves the comp once the
//! viewer closes.

use std::future::Future;
use std::sync::{Arc, Weak};
use std::time::Duration;

use streamlib_node_schema::pin_type::PinType;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DisplayViewAViewerAsksFor, DisplayViewOfAViewer, ListColorSpacesToolResult,
};
use uuid::Uuid;

use super::{OutputPortViewerHeldOpen, ThePortAViewerReads, the_port_a_viewer_reads};
use crate::core::compiler::compiler_ops::project_ocio_listed_in_the_projects_interpreter::list_a_projects_color_config;
use crate::core::descriptors::NodeClassImportPath;
use crate::core::error::{Error, Result, WhyANodeOfAProjectIsNotRunning};
use crate::core::graph::display_view_of_a_viewer::{
    DISPLAY_VIEW_OF_A_VIEWER_DISPLAY_INPUT, DISPLAY_VIEW_OF_A_VIEWER_DISPLAYED_OUTPUT,
    DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE, DISPLAY_VIEW_OF_A_VIEWER_PICTURE_INPUT,
    DISPLAY_VIEW_OF_A_VIEWER_VIEW_INPUT,
};
use crate::core::graph::{
    GraphNodeWithComponents, InputLinkPortRef, NodeRunId, StateComponent,
    names_listed_for_a_refusal,
};
use crate::core::nodes::NodeSpec;
use crate::core::runtime::operations_runtime::remove_node_impl;
use crate::core::runtime::{LoadedProjectInThisRuntime, RuntimeOperations};

/// How long an open waits for the display view it added to run, its helper process started and
/// its node type described.
const A_DISPLAY_VIEW_RUNS_WITHIN: Duration = Duration::from_secs(30);

/// How often an open asks whether the display view it added runs.
const HOW_OFTEN_AN_OPEN_ASKS_WHETHER_ITS_DISPLAY_VIEW_RUNS: Duration = Duration::from_millis(50);

/// The prefix of the name a display view takes, followed by its UUID, so no name a person gives
/// a node of the project meets it.
const DISPLAY_VIEW_NAME_PREFIX: &str = "viewer-display-view-";

/// The display view a viewer reads, in the project while the viewer stays open; dropped, it and
/// its link are taken out of the project as a removal of any node is, off the thread that drops
/// it, which may be one of the engine's async workers.
pub(super) struct DisplayViewDrawnForAViewer {
    project: Weak<LoadedProjectInThisRuntime>,
    node_run_id: NodeRunId,
}

impl Drop for DisplayViewDrawnForAViewer {
    fn drop(&mut self) {
        let project = self.project.clone();
        let node_run_id = self.node_run_id.clone();
        let take_it_out = move || {
            let Some(project) = project.upgrade() else {
                return;
            };
            let stands = project.compiler.scope_reading(|graph| {
                graph
                    .traversal()
                    .v(&node_run_id)
                    .first()
                    .is_some_and(|node| node.stands())
            });
            if !stands {
                return;
            }
            let removed = node_run_id.clone();
            if let Err(not_removed) = project.in_one_commit_from_synchronous_code(move |change| {
                remove_node_impl(change, removed)
            }) {
                tracing::warn!(
                    %node_run_id,
                    %not_removed,
                    "a viewer's display view was not taken out of its project"
                );
            }
        };
        if let Err(spawn_failure) = std::thread::Builder::new()
            .name("viewer-display-view-removal".to_string())
            .spawn(take_it_out)
        {
            tracing::warn!(
                node_run_id = %self.node_run_id,
                %spawn_failure,
                "a viewer's display view stays in its stream: its removal could not start"
            );
        }
    }
}

/// The port a viewer through a display view named, as its answer names it.
struct TheViewedPort {
    node_id: String,
    port: String,
    node_name: String,
}

impl OutputPortViewerHeldOpen {
    /// This viewer, of the output of `display_view_drawn`, as a viewer of `viewed_port` through
    /// `display_view`.
    fn taken_through(
        mut self,
        display_view_drawn: DisplayViewDrawnForAViewer,
        viewed_port: TheViewedPort,
        display_view: DisplayViewOfAViewer,
    ) -> Self {
        self.hand_off.node_id = viewed_port.node_id;
        self.hand_off.port = viewed_port.port;
        self.hand_off.node_name = viewed_port.node_name;
        self.hand_off.display_view = Some(display_view);
        self._display_view_drawn_for_this_viewer = Some(display_view_drawn);
        self
    }
}

/// Where a display view an open added stands.
enum WhereTheDisplayViewStands {
    LeftTheProject,
    Failed(String),
    Runs(Uuid),
    Starting,
}

impl LoadedProjectInThisRuntime {
    /// Hold Texture output `port_name` of the node whose UUID is `node_id` open for a viewer that
    /// reads each of its frames through the view onto the display `asked` names, of the
    /// project's OCIO config, as an Output transform node on the port hands it on, or as written
    /// where the frame names no color space or is already display color. The runtime runs a
    /// display view linked from the port for the viewer, which neither `graph` nor the project's
    /// document holds, and the answer says how to subscribe to its output. Refused as a viewer
    /// of the port is, for a port carrying no Texture, a display or view the config does not
    /// hold, and a display view that does not run, leaving no display view in the project.
    pub(crate) async fn open_a_viewer_through_a_display_view_holding_its_channel(
        &self,
        node_id: &str,
        port_name: &str,
        process_id_of_the_viewer: Option<u32>,
        asked: DisplayViewAViewerAsksFor,
    ) -> Result<OutputPortViewerHeldOpen> {
        self.open_a_viewer_through_a_display_view_listed_by(
            node_id,
            port_name,
            process_id_of_the_viewer,
            asked,
            self.the_projects_color_config_listing(),
        )
        .await
    }

    /// [`Self::open_a_viewer_through_a_display_view_holding_its_channel`], the project's OCIO
    /// config listed by `listing`, awaited once the port is known to carry a Texture.
    pub(super) async fn open_a_viewer_through_a_display_view_listed_by(
        &self,
        node_id: &str,
        port_name: &str,
        process_id_of_the_viewer: Option<u32>,
        asked: DisplayViewAViewerAsksFor,
        listing: impl Future<Output = Result<ListColorSpacesToolResult>>,
    ) -> Result<OutputPortViewerHeldOpen> {
        let viewed = self
            .the_texture_port_a_display_view_reads(node_id, port_name)
            .await?;
        let color_space = the_color_space_a_listed_view_writes(&listing.await?, &asked)?;
        let display_view_drawn = self.run_a_display_view_from(&viewed, &asked).await?;
        let display_view_node_uuid = self
            .once_the_display_view_runs(&display_view_drawn.node_run_id)
            .await?;
        let viewer_held_open = self
            .open_a_viewer_of_an_output_port_holding_its_channel(
                &display_view_node_uuid.to_string(),
                DISPLAY_VIEW_OF_A_VIEWER_DISPLAYED_OUTPUT,
                process_id_of_the_viewer,
            )
            .await?;
        Ok(viewer_held_open.taken_through(
            display_view_drawn,
            TheViewedPort {
                node_id: node_id.to_string(),
                port: port_name.to_string(),
                node_name: viewed.node_name,
            },
            DisplayViewOfAViewer {
                display: asked.display,
                view: asked.view,
                color_space,
            },
        ))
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
            self.why_a_node_of_this_project_that_has_not_failed_does_not_run();
        let compiler = Arc::clone(&self.compiler);
        let project_id = self.project_id().to_string();
        let (node_id, port_name) = (node_id.to_string(), port_name.to_string());
        tokio::task::spawn_blocking(
            crate::core::logging::carrying_this_threads_project_log_route_entry(move || {
                compiler.scope_reading(|graph| -> Result<ThePortAViewerReads> {
                    let viewed = the_port_a_viewer_reads(
                        graph,
                        &project_id,
                        (&node_id, &port_name),
                        running_port_a_fragments_output_reads.as_ref(),
                        why_a_node_that_has_not_failed_does_not_run,
                    )?;
                    refuse_a_display_view_of_a_port_carrying_no_texture(
                        &project_id,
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
        })?
    }

    /// What the project's OCIO config offers, as its interpreter lists it.
    async fn the_projects_color_config_listing(&self) -> Result<ListColorSpacesToolResult> {
        let project_directory = self.project_directory().to_path_buf();
        tokio::task::spawn_blocking(move || list_a_projects_color_config(&project_directory))
            .await
            .map_err(|join_failure| {
                Error::Runtime(format!(
                    "the color config listing of a display view failed to join: {join_failure}"
                ))
            })?
    }

    /// Run a display view of `asked` linked from `viewed`'s port; refused, leaving no display
    /// view in the project, when its add or its link is refused.
    async fn run_a_display_view_from(
        &self,
        viewed: &ThePortAViewerReads,
        asked: &DisplayViewAViewerAsksFor,
    ) -> Result<DisplayViewDrawnForAViewer> {
        let node_type = NodeClassImportPath::new(DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE)
            .map_err(|refusal| Error::Configuration(refusal.to_string()))?;
        let node_uuid = Uuid::new_v4();
        let spec = NodeSpec::new(
            node_type,
            serde_json::json!({
                DISPLAY_VIEW_OF_A_VIEWER_DISPLAY_INPUT: asked.display,
                DISPLAY_VIEW_OF_A_VIEWER_VIEW_INPUT: asked.view,
            }),
        )
        .with_node_uuid(node_uuid)
        .with_display_name(format!("{DISPLAY_VIEW_NAME_PREFIX}{}", node_uuid.simple()));
        let added = match self.add_node_async(spec).await {
            Ok(added) => added,
            Err(refusal) => {
                self.take_out_the_node_a_refused_add_left(node_uuid, &refusal)
                    .await;
                return Err(refusal);
            }
        };
        let display_view_drawn = DisplayViewDrawnForAViewer {
            project: Arc::downgrade(&self.this_project_held_for_a_task()?),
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

    /// Where the display view `node_run_id` stands now.
    fn where_the_display_view_stands(&self, node_run_id: &NodeRunId) -> WhereTheDisplayViewStands {
        self.compiler.scope_reading(|graph| {
            let Some(node) = graph.traversal().v(node_run_id).first() else {
                return WhereTheDisplayViewStands::LeftTheProject;
            };
            if let Some(failed_because) = node
                .get::<StateComponent>()
                .and_then(|state| state.clone_inner().failure_reason())
            {
                return WhereTheDisplayViewStands::Failed(failed_because);
            }
            if node.runs_its_node() {
                WhereTheDisplayViewStands::Runs(node.node_uuid)
            } else {
                WhereTheDisplayViewStands::Starting
            }
        })
    }

    /// The UUID of the display view `node_run_id` once it runs; refused with why when it fails,
    /// leaves the project, or does not run within [`A_DISPLAY_VIEW_RUNS_WITHIN`].
    async fn once_the_display_view_runs(&self, node_run_id: &NodeRunId) -> Result<Uuid> {
        let gave_up_at = tokio::time::Instant::now() + A_DISPLAY_VIEW_RUNS_WITHIN;
        loop {
            match self.where_the_display_view_stands(node_run_id) {
                WhereTheDisplayViewStands::Runs(node_uuid) => return Ok(node_uuid),
                WhereTheDisplayViewStands::LeftTheProject => {
                    return Err(Error::Runtime(
                        "the display view a viewer was to read left the project as it started"
                            .to_string(),
                    ));
                }
                WhereTheDisplayViewStands::Failed(failed_because) => {
                    return Err(Error::NodeOfAProjectIsNotRunning {
                        not_running_because: WhyANodeOfAProjectIsNotRunning::NodeFailed,
                        runtime_words: format!(
                            "the display view a viewer was to read failed: {failed_because}"
                        ),
                    });
                }
                WhereTheDisplayViewStands::Starting
                    if tokio::time::Instant::now() >= gave_up_at =>
                {
                    return Err(Error::NodeOfAProjectIsNotRunning {
                        not_running_because: WhyANodeOfAProjectIsNotRunning::Preparing,
                        runtime_words: format!(
                            "the display view a viewer was to read did not run within {}s",
                            A_DISPLAY_VIEW_RUNS_WITHIN.as_secs()
                        ),
                    });
                }
                WhereTheDisplayViewStands::Starting => {
                    tokio::time::sleep(HOW_OFTEN_AN_OPEN_ASKS_WHETHER_ITS_DISPLAY_VIEW_RUNS).await
                }
            }
        }
    }
}

/// Refuse a display view of output `port_name` of the node `node_id`, in the project
/// `project_id`, when `viewed` carries no Texture: a display view draws pictures.
fn refuse_a_display_view_of_a_port_carrying_no_texture(
    project_id: &str,
    (node_id, port_name): (&str, &str),
    viewed: &ThePortAViewerReads,
) -> Result<()> {
    match &viewed.pin_type {
        Some(PinType::Texture { .. }) => Ok(()),
        carried => Err(Error::Link(format!(
            "port `{port_name}` of node `{node_id}` ({}) of the project `{project_id}` is viewed \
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

/// The color space the view onto the display `asked` names writes, as `listing` lists the
/// config; refused, naming what the config holds, for a display or view it does not hold.
pub(super) fn the_color_space_a_listed_view_writes(
    listing: &ListColorSpacesToolResult,
    asked: &DisplayViewAViewerAsksFor,
) -> Result<String> {
    let (display, view) = (&asked.display, &asked.view);
    let quoted = |names: &mut dyn Iterator<Item = &String>| {
        names_listed_for_a_refusal(names.map(|name| format!("{name:?}")), "none")
    };
    let Some(listed_display) = listing
        .displays
        .iter()
        .find(|listed| &listed.name == display)
    else {
        return Err(Error::Configuration(format!(
            "the OCIO config {} has no display {display:?}; it has {}",
            listing.ocio,
            quoted(&mut listing.displays.iter().map(|listed| &listed.name))
        )));
    };
    if !listed_display.views.iter().any(|listed| listed == view) {
        return Err(Error::Configuration(format!(
            "the display {display:?} of the OCIO config {} has no view {view:?}; it has {}",
            listing.ocio,
            quoted(&mut listed_display.views.iter())
        )));
    }
    listed_display
        .color_space_of_each_view
        .get(view)
        .cloned()
        .ok_or_else(|| {
            Error::Configuration(format!(
                "the listing of the OCIO config {} names no color space the view {view:?} onto \
                 {display:?} writes: the project's tatolab-sdk predates it",
                listing.ocio
            ))
        })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod viewer_lifetime_tests;
