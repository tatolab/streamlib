// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The node the runtime runs for a port viewer that asks for a display and view: linked from the
//! port the viewer names, it takes each frame through that view of the project's OCIO config,
//! and the viewer reads its output. It is the viewer's, not the stream's: `graph` never lists it
//! or its link, a reconcile to the stream's document never takes it out, and no edit draws it
//! into the document.

use crate::core::compiler::compiler_ops::function_node_pool::is_the_function_node_pool_type;
use crate::core::descriptors::NodeClassImportPath;
use crate::core::graph::{Graph, Link, NodeRunId};

/// The node type a viewer's display view runs as.
pub(crate) const DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE: &str =
    "tatolab.stream._display_view_of_a_viewer:DisplayViewOfAViewer";

/// The input the viewed port links into.
pub(crate) const DISPLAY_VIEW_OF_A_VIEWER_PICTURE_INPUT: &str = "picture";

/// The output the viewer reads.
pub(crate) const DISPLAY_VIEW_OF_A_VIEWER_DISPLAYED_OUTPUT: &str = "displayed";

/// The input naming the display.
pub(crate) const DISPLAY_VIEW_OF_A_VIEWER_DISPLAY_INPUT: &str = "display";

/// The input naming the view.
pub(crate) const DISPLAY_VIEW_OF_A_VIEWER_VIEW_INPUT: &str = "view";

/// Whether `node_type` is a viewer's display view.
pub(crate) fn is_the_display_view_of_a_viewer_type(node_type: &NodeClassImportPath) -> bool {
    node_type.as_str() == DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE
}

/// Whether `node_type` is one the runtime runs for itself and no graph draws, so no catalog
/// offers it: the stream's function node pool, and a viewer's display view.
pub(crate) fn is_a_node_type_the_runtime_runs_for_itself(node_type: &NodeClassImportPath) -> bool {
    is_the_function_node_pool_type(node_type) || is_the_display_view_of_a_viewer_type(node_type)
}

/// Whether the node `node_run_id` of `graph` is a viewer's display view.
pub(crate) fn is_a_display_view_of_a_viewer(graph: &Graph, node_run_id: &NodeRunId) -> bool {
    graph
        .traversal()
        .v(node_run_id)
        .first()
        .is_some_and(|node| is_the_display_view_of_a_viewer_type(&node.node_type))
}

/// Whether `link` of `graph` runs into or out of a viewer's display view.
pub(crate) fn is_a_link_of_a_display_view_of_a_viewer(graph: &Graph, link: &Link) -> bool {
    is_a_display_view_of_a_viewer(graph, link.source().node_run_id())
        || is_a_display_view_of_a_viewer(graph, link.to_port().node_run_id())
}
