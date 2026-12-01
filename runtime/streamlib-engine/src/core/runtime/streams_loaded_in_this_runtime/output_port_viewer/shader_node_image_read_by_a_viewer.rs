// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A viewer's read of a shader node fused into another node's island: a fused node writes no
//! Image of its own, so while a viewer reads it the node leaves the island and writes its Image,
//! and it fuses again once no viewer does. The stream plays on through both, as it does through
//! a link that splits or joins a fused group.

use std::sync::Arc;

use crate::core::compiler::compiler_ops::shader_node_island::{
    a_viewer_began_reading_the_image_of, a_viewer_stopped_reading_the_image_of, is_a_shader_node,
    is_fused_into_the_shader_node_island_of_another, was_placed_fused_into_the_island_of_another,
};
use crate::core::compiler::{Compiler, PendingOperation};
use crate::core::context::RuntimeContext;
use crate::core::error::Result;
use crate::core::graph::NodeRunId;
use crate::core::pubsub::{LoadedStreamIdentity, RuntimeEvent};

/// One viewer reading a shader node's Image, counted on the node while it stays open; dropped,
/// the count falls, and the node fuses again once it reaches none.
pub(super) struct ShaderNodeImageReadByAViewer {
    compiler: Arc<Compiler>,
    stream: LoadedStreamIdentity,
    node_run_id: NodeRunId,
}

impl ShaderNodeImageReadByAViewer {
    /// Count a viewer reading the Image of `node_run_id` when it is a shader node, and, when the
    /// node was fused into another's island, compile against `runtime_ctx` the island placed
    /// anew without it, so the node writes its Image by the time this answers; `None` for a node
    /// that is no shader node.
    pub(super) fn began(
        compiler: &Arc<Compiler>,
        stream: &LoadedStreamIdentity,
        runtime_ctx: &Arc<RuntimeContext>,
        node_run_id: &NodeRunId,
    ) -> Result<Option<Self>> {
        let leaves_its_island = compiler.scope(|graph, tx| {
            if !is_a_shader_node(graph, node_run_id) {
                return None;
            }
            let leaves_its_island = a_viewer_began_reading_the_image_of(graph, node_run_id)
                && was_placed_fused_into_the_island_of_another(graph, node_run_id);
            if leaves_its_island {
                tx.log(
                    PendingOperation::PlaceAnewTheIslandOfAShaderNodeWhoseViewersChanged(
                        node_run_id.clone(),
                    ),
                );
            }
            Some(leaves_its_island)
        });
        let Some(leaves_its_island) = leaves_its_island else {
            return Ok(None);
        };
        let read_by_a_viewer = Self {
            compiler: Arc::clone(compiler),
            stream: stream.clone(),
            node_run_id: node_run_id.clone(),
        };
        if leaves_its_island {
            compiler.commit(runtime_ctx)?;
        }
        Ok(Some(read_by_a_viewer))
    }
}

impl Drop for ShaderNodeImageReadByAViewer {
    fn drop(&mut self) {
        let fuses_again = self.compiler.scope(|graph, tx| {
            let fuses_again = a_viewer_stopped_reading_the_image_of(graph, &self.node_run_id)
                && is_fused_into_the_shader_node_island_of_another(graph, &self.node_run_id);
            if fuses_again {
                tx.log(
                    PendingOperation::PlaceAnewTheIslandOfAShaderNodeWhoseViewersChanged(
                        self.node_run_id.clone(),
                    ),
                );
            }
            fuses_again
        });
        if fuses_again {
            self.stream
                .publish_on_this_streams_topic(RuntimeEvent::GraphDidChange);
        }
    }
}
