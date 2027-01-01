// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The kernels the shader node islands an edit places anew will run, worked out before the edit
//! is compiled, so they are compiled while the islands placed now go on drawing.

use std::collections::{HashMap, HashSet};

use super::{
    ImageAShaderNodeReads, ShaderNodeImageReadByViewersComponent,
    ShaderNodeIslandHostedHereComponent, a_viewer_began_reading_the_image_of,
    a_viewer_reads_the_image_of, the_host_input_port_a_member_input_is_read_at,
    the_host_of_the_shader_node_island_of, the_host_the_island_of_a_fused_node_was_placed_on,
    the_links_into_that_stand, the_shader_node_island_hosted_by, the_shader_nodes_an_edit_reaches,
    was_placed_fused_into_the_island_of_another,
};
use crate::core::compiler::compiler_ops::shader_node_island_program::{
    ShaderNodeIslandProgram, ShaderNodeKernelSource,
};
use crate::core::compiler::compiler_ops::shader_node_program::{
    ShaderNodeImageInputBacking, ShaderNodeInputValueType,
};
use crate::core::graph::{Graph, GraphNodeWithComponents, NodeRunId};

/// Each kernel the islands of `graph` run once a first viewer reads the Image of `viewed`, of each
/// island that changes, for the Images the running islands last read; none for a node a viewer
/// reads already. An island that reads an Image none has read yet is left out: its evaluator
/// compiles its kernels at its first frame.
///
/// The viewer is counted only while this reads the islands, so the graph is left telling where
/// each node is evaluated now: a value set on one of them meanwhile reaches the island that runs.
pub(crate) fn the_kernels_of_the_islands_once_a_viewer_reads(
    graph: &mut Graph,
    viewed: &NodeRunId,
) -> Vec<ShaderNodeKernelSource> {
    if a_viewer_reads_the_image_of(graph, viewed) {
        return Vec::new();
    }
    a_viewer_began_reading_the_image_of(graph, viewed);
    let kernels = the_kernels_of_the_islands_changed_around(graph, viewed);
    if let Some(viewed) = graph.traversal_mut().v(viewed).first_mut() {
        viewed.remove::<ShaderNodeImageReadByViewersComponent>();
    }
    kernels
}

fn the_kernels_of_the_islands_changed_around(
    graph: &Graph,
    viewed: &NodeRunId,
) -> Vec<ShaderNodeKernelSource> {
    let hosts: HashSet<NodeRunId> =
        the_shader_nodes_an_edit_reaches(graph, &[], &[], &[], std::slice::from_ref(viewed))
            .iter()
            .map(|node_id| the_host_of_the_shader_node_island_of(graph, node_id))
            .collect();
    let mut islands = IslandsOnceEdited {
        graph,
        read_by_host: HashMap::new(),
    };
    hosts
        .iter()
        .filter_map(|host_id| {
            let island = islands.the_island_hosted_by(host_id)?;
            (!island.stays).then(|| island.kernel_sources())
        })
        .flatten()
        .collect()
}

/// An island as an edit leaves it, with the Image each of its input ports reads.
#[derive(Clone)]
struct AnIslandOnceEdited {
    island: ShaderNodeIslandProgram,
    images_read: HashMap<String, ImageAShaderNodeReads>,
    /// Whether its host runs it already.
    stays: bool,
}

impl AnIslandOnceEdited {
    fn kernel_sources(&self) -> Vec<ShaderNodeKernelSource> {
        self.island.the_kernel_sources_reading(&self.images_read)
    }

    /// The Image it writes, as the shader node reading it reads it.
    fn the_image_it_writes(&self) -> Option<ImageAShaderNodeReads> {
        let (extents, formats) = self
            .island
            .the_images_its_members_compute(&self.images_read);
        let format = *formats.last()?;
        Some(ImageAShaderNodeReads {
            backing: ShaderNodeImageInputBacking::of_a_registered_texture_of(format)?,
            format,
            extent: *extents.last()?,
        })
    }
}

/// The islands of `graph` as an edit leaves them, each read once.
struct IslandsOnceEdited<'graph> {
    graph: &'graph Graph,
    /// `None` for one that cannot be worked out, or that reads its own Image.
    read_by_host: HashMap<NodeRunId, Option<AnIslandOnceEdited>>,
}

impl IslandsOnceEdited<'_> {
    fn the_island_hosted_by(&mut self, host_id: &NodeRunId) -> Option<AnIslandOnceEdited> {
        if let Some(read) = self.read_by_host.get(host_id) {
            return read.clone();
        }
        self.read_by_host.insert(host_id.clone(), None);
        let read = self.read_the_island_hosted_by(host_id);
        self.read_by_host.insert(host_id.clone(), read.clone());
        read
    }

    fn read_the_island_hosted_by(&mut self, host_id: &NodeRunId) -> Option<AnIslandOnceEdited> {
        let graph = self.graph;
        let (island, member_ids) = the_shader_node_island_hosted_by(graph, host_id).ok()?;
        let mut images_read = HashMap::new();
        for (member_id, member) in member_ids.iter().zip(island.members()) {
            for input in &member.program.inputs {
                if !matches!(input.value_type, ShaderNodeInputValueType::ImageFrame) {
                    continue;
                }
                let links_in = the_links_into_that_stand(graph, member_id);
                let source = links_in
                    .iter()
                    .find(|link| link.to_port().port_name() == input.port)
                    .map(|link| link.source().node_run_id())?;
                if member_ids.contains(source) {
                    continue;
                }
                let image = if super::is_a_shader_node(graph, source) {
                    self.the_island_hosted_by(source)?.the_image_it_writes()?
                } else {
                    the_image_last_read_by(graph, member_id, &input.port)?
                };
                images_read.insert(
                    the_host_input_port_a_member_input_is_read_at(host_id, member_id, &input.port),
                    image,
                );
            }
        }
        let stays = graph
            .traversal()
            .v(host_id)
            .first()?
            .get::<ShaderNodeIslandHostedHereComponent>()
            .is_some_and(|hosted| hosted.member_nodes_in_evaluation_order == member_ids);
        Some(AnIslandOnceEdited {
            island,
            images_read,
            stays,
        })
    }
}

/// The Image input `port` of shader node `node_id` last read, where its island is placed now.
fn the_image_last_read_by(
    graph: &Graph,
    node_id: &NodeRunId,
    port: &str,
) -> Option<ImageAShaderNodeReads> {
    let host_id = if was_placed_fused_into_the_island_of_another(graph, node_id) {
        the_host_the_island_of_a_fused_node_was_placed_on(graph, node_id)?
    } else {
        node_id.clone()
    };
    graph
        .traversal()
        .v(&host_id)
        .first()?
        .get::<ShaderNodeIslandHostedHereComponent>()?
        .handed_to_its_evaluator
        .the_image_last_read_at(&the_host_input_port_a_member_input_is_read_at(
            &host_id, node_id, port,
        ))
}
