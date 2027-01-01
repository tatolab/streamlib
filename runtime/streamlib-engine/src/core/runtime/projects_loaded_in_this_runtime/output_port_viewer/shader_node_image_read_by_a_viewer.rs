// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A viewer's read of a shader node fused into another node's island: a fused node writes no
//! Image of its own, so while a viewer reads it the node leaves the island and writes its Image,
//! and it fuses again once no viewer has read it for a moment. The project plays on through both,
//! as it does through a link that splits or joins a fused group.

use std::sync::Arc;
use std::time::Duration;

use crate::core::compiler::compiler_ops::shader_node_island::{
    a_viewer_began_reading_the_image_of, a_viewer_stopped_reading_the_image_of, is_a_shader_node,
    is_fused_into_the_shader_node_island_of_another, keep_the_kernels_prepared_while_it_is_viewed,
    the_kernels_of_the_islands_once_a_viewer_reads, the_last_viewer_closed_for_good,
    was_placed_fused_into_the_island_of_another,
};
use crate::core::compiler::compiler_ops::shader_node_native_evaluator::ShaderNodeKernelsPrepared;
use crate::core::compiler::{Compiler, PendingOperation};
use crate::core::context::RuntimeContext;
use crate::core::error::Result;
use crate::core::graph::NodeRunId;
use crate::core::pubsub::{LoadedProjectIdentity, RuntimeEvent};

/// How long a shader node no viewer reads stays out of its group before it fuses again. Leaving
/// the group restarts the node, and a client that closes its viewer while the node starts and
/// opens it again once it runs, as the studio's does, would otherwise fuse and split the node
/// again on every open, restarting it each time.
const A_NODE_NO_VIEWER_READS_FUSES_AGAIN_AFTER: Duration = Duration::from_secs(2);

/// One viewer reading a shader node's Image, counted on the node while it stays open; dropped,
/// the count falls, and once it has stayed at none for
/// [`A_NODE_NO_VIEWER_READS_FUSES_AGAIN_AFTER`] the node fuses again.
pub(super) struct ShaderNodeImageReadByAViewer {
    compiler: Arc<Compiler>,
    project: LoadedProjectIdentity,
    node_run_id: NodeRunId,
}

impl ShaderNodeImageReadByAViewer {
    /// Count a viewer reading the Image of `node_run_id` when it is a shader node, and, when the
    /// node was fused into another's island, compile against `runtime_ctx` the island placed
    /// anew without it, so the node writes its Image by the time this answers; `None` for a node
    /// that is no shader node. The kernels of the islands placed anew are compiled first, while
    /// the island placed now goes on drawing.
    pub(super) fn began(
        compiler: &Arc<Compiler>,
        project: &LoadedProjectIdentity,
        runtime_ctx: &Arc<RuntimeContext>,
        node_run_id: &NodeRunId,
    ) -> Result<Option<Self>> {
        let was_fused_as_it_opened = compiler
            .scope_reading(|graph| was_placed_fused_into_the_island_of_another(graph, node_run_id));
        let kernels_prepared = was_fused_as_it_opened.then(|| {
            let kernel_sources = compiler.scope(|graph, _tx| {
                the_kernels_of_the_islands_once_a_viewer_reads(graph, node_run_id)
            });
            ShaderNodeKernelsPrepared::of_the_sources(&runtime_ctx.gpu, &kernel_sources)
        });
        let places_its_island_anew = compiler.scope(|graph, tx| {
            if !is_a_shader_node(graph, node_run_id) {
                return None;
            }
            a_viewer_began_reading_the_image_of(graph, node_run_id);
            let is_placed_fused = was_placed_fused_into_the_island_of_another(graph, node_run_id);
            if is_placed_fused {
                if let Some(kernels_prepared) = kernels_prepared {
                    keep_the_kernels_prepared_while_it_is_viewed(
                        graph,
                        node_run_id,
                        kernels_prepared,
                    );
                }
                tx.log(
                    PendingOperation::PlaceAnewTheIslandOfAShaderNodeWhoseViewersChanged(
                        node_run_id.clone(),
                    ),
                );
            }
            Some(is_placed_fused)
        });
        let Some(places_its_island_anew) = places_its_island_anew else {
            return Ok(None);
        };
        let read_by_a_viewer = Self {
            compiler: Arc::clone(compiler),
            project: project.clone(),
            node_run_id: node_run_id.clone(),
        };
        // A viewer opened beside the one that takes the node out of its island waits for that
        // commit too, so the node writes its Image for both.
        if was_fused_as_it_opened || places_its_island_anew {
            compiler.commit(runtime_ctx)?;
        }
        Ok(Some(read_by_a_viewer))
    }
}

impl Drop for ShaderNodeImageReadByAViewer {
    fn drop(&mut self) {
        let Some(closed) = self
            .compiler
            .scope(|graph, _tx| a_viewer_stopped_reading_the_image_of(graph, &self.node_run_id))
        else {
            return;
        };
        let compiler = Arc::clone(&self.compiler);
        let project = self.project.clone();
        let node_run_id = self.node_run_id.clone();
        let fuse_again_unless_read_again = move || {
            std::thread::sleep(A_NODE_NO_VIEWER_READS_FUSES_AGAIN_AFTER);
            // A viewer opened since, or a later close, keeps the node out of its group for now;
            // a node the project no longer holds, or one that would fuse into no island, stays.
            let fuses_again = compiler.scope(|graph, tx| {
                let fuses_again = the_last_viewer_closed_for_good(graph, &node_run_id, closed)
                    && is_fused_into_the_shader_node_island_of_another(graph, &node_run_id)
                    && !was_placed_fused_into_the_island_of_another(graph, &node_run_id);
                if fuses_again {
                    tx.log(
                        PendingOperation::PlaceAnewTheIslandOfAShaderNodeWhoseViewersChanged(
                            node_run_id.clone(),
                        ),
                    );
                }
                fuses_again
            });
            if fuses_again {
                project.publish_on_this_projects_topic(RuntimeEvent::GraphDidChange);
            }
        };
        if let Err(spawn_failure) = std::thread::Builder::new()
            .name("shader-node-fuses-again".to_string())
            .spawn(fuse_again_unless_read_again)
        {
            tracing::warn!(
                "a shader node no viewer reads stays out of its group: its fuse could not be \
                 waited on: {spawn_failure}"
            );
        }
    }
}
