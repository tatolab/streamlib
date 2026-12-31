// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The render graph compile's tests, all pure data: no device is opened.

mod compiles_kept_tests;
mod contents_checker;
mod culled_pass_tests;
mod every_topological_order_tests;
mod golden_barrier_list_tests;
mod meshes_built_again_tests;
mod order_of_the_lists_tests;
mod reference_checker;
mod rendering_scope_tests;
mod scene_render_graph_tests;

use streamlib_consumer_rhi::VulkanLayout;

use super::{
    AfterTheGraph, GraphAccess, GraphAccessKind, GraphBarrierBatch, GraphPassKind, GraphResource,
    GraphResourceKey, PassOfTheGraph, RenderGraphOfOneCompile, RenderGraphRefused,
    SubresourceState, SubresourcesWritten, TargetLoad, TargetStore,
};
use crate::vulkan::rhi::{BarrierBatch, ImageAspect, StagesAndAccesses, VulkanAccess, VulkanStage};

/// A flat color image of one level, keyed `key`, entering as `entry`.
fn color_image(
    key: u64,
    name: &str,
    entry: SubresourceState,
    after: AfterTheGraph,
) -> GraphResource {
    GraphResource {
        key: GraphResourceKey::Image(key),
        name: name.to_owned(),
        mip_levels: 1,
        array_layers: 1,
        aspect: ImageAspect::Color,
        written_before: SubresourcesWritten::default(),
        entry,
        rests_in: VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        after_the_graph: after,
    }
}

/// A buffer keyed `key`, entering as `entry`.
fn buffer(key: u64, name: &str, entry: SubresourceState, after: AfterTheGraph) -> GraphResource {
    GraphResource {
        key: GraphResourceKey::Buffer(key),
        name: name.to_owned(),
        mip_levels: 1,
        array_layers: 1,
        aspect: ImageAspect::Color,
        written_before: SubresourcesWritten::default(),
        entry,
        rests_in: VulkanLayout::UNDEFINED,
        after_the_graph: after,
    }
}

/// `kind` of level 0 of layer 0 of the resource at `resource`, made in
/// `shader_stages`.
fn access(resource: usize, kind: GraphAccessKind, shader_stages: VulkanStage) -> GraphAccess {
    GraphAccess {
        resource,
        kind,
        shader_stages,
        levels: 0..1,
        layers: 0..1,
        leaves_texels_alone: false,
        volume_slice: None,
    }
}

/// How many pixels every test draw covers.
const EXTENT: (u32, u32) = (64, 64);

/// A draw over [`EXTENT`].
const RASTER: GraphPassKind = GraphPassKind::Raster { extent: EXTENT };

/// A color target starting as `load` says, its contents kept.
fn color_target(load: TargetLoad) -> GraphAccessKind {
    GraphAccessKind::ColorTarget {
        load,
        store: TargetStore::Keep,
    }
}

/// A depth target starting as `load` says, its contents kept.
fn depth_target(load: TargetLoad) -> GraphAccessKind {
    GraphAccessKind::DepthTarget {
        load,
        store: TargetStore::Keep,
    }
}

/// A pass `name`.
fn pass(name: &str, kind: GraphPassKind, accesses: Vec<GraphAccess>) -> PassOfTheGraph {
    PassOfTheGraph {
        name: name.to_owned(),
        kind,
        accesses,
    }
}

/// A full-screen draw sampling `sampled` in its fragment shader into the
/// color target at `target`, which starts as `load` says.
fn draw(name: &str, sampled: &[usize], target: usize, load: TargetLoad) -> PassOfTheGraph {
    let mut accesses: Vec<GraphAccess> = sampled
        .iter()
        .map(|resource| {
            access(
                *resource,
                GraphAccessKind::SampledRead,
                VulkanStage::FRAGMENT_SHADER,
            )
        })
        .collect();
    accesses.push(access(target, color_target(load), VulkanStage::NONE));
    pass(name, RASTER, accesses)
}

/// A compute dispatch writing the storage image at `written`, sampling
/// `sampled`.
fn dispatch(name: &str, sampled: &[usize], written: usize) -> PassOfTheGraph {
    let mut accesses: Vec<GraphAccess> = sampled
        .iter()
        .map(|resource| {
            access(
                *resource,
                GraphAccessKind::SampledRead,
                VulkanStage::COMPUTE_SHADER,
            )
        })
        .collect();
    accesses.push(access(
        written,
        GraphAccessKind::StorageImage {
            reads: false,
            writes: true,
        },
        VulkanStage::COMPUTE_SHADER,
    ));
    pass(name, GraphPassKind::Compute, accesses)
}

/// A copy of the whole of `source` into `destination`.
fn copy(name: &str, source: usize, destination: usize) -> PassOfTheGraph {
    pass(
        name,
        GraphPassKind::Copy,
        vec![
            access(source, GraphAccessKind::TransferSource, VulkanStage::NONE),
            access(
                destination,
                GraphAccessKind::TransferDestination { discards: false },
                VulkanStage::NONE,
            ),
        ],
    )
}

/// An image a write outside the graph left in `SHADER_READ_ONLY_OPTIMAL`,
/// visible to every later command.
fn imported_and_sampled() -> SubresourceState {
    SubresourceState::visible_to_every_later_command(VulkanLayout::SHADER_READ_ONLY_OPTIMAL)
}

/// The names of the stage bits in `stages`, joined by `|`.
fn stage_names(stages: VulkanStage) -> String {
    const NAMED: [(VulkanStage, &str); 13] = [
        (VulkanStage::VERTEX_INPUT, "VERTEX_INPUT"),
        (VulkanStage::VERTEX_SHADER, "VERTEX_SHADER"),
        (VulkanStage::FRAGMENT_SHADER, "FRAGMENT_SHADER"),
        (VulkanStage::EARLY_FRAGMENT_TESTS, "EARLY_FRAGMENT_TESTS"),
        (VulkanStage::LATE_FRAGMENT_TESTS, "LATE_FRAGMENT_TESTS"),
        (
            VulkanStage::COLOR_ATTACHMENT_OUTPUT,
            "COLOR_ATTACHMENT_OUTPUT",
        ),
        (VulkanStage::COMPUTE_SHADER, "COMPUTE_SHADER"),
        (VulkanStage::RAY_TRACING_SHADER, "RAY_TRACING_SHADER"),
        (VulkanStage::ACCELERATION_STRUCTURE_BUILD, "STRUCTURE_BUILD"),
        (VulkanStage::ALL_TRANSFER, "ALL_TRANSFER"),
        (VulkanStage::HOST, "HOST"),
        (VulkanStage::ALL_GRAPHICS, "ALL_GRAPHICS"),
        (VulkanStage::ALL_COMMANDS, "ALL_COMMANDS"),
    ];
    names_of(stages.0, &NAMED.map(|(stage, name)| (stage.0, name)))
}

/// The names of the access bits in `accesses`, joined by `|`.
fn access_names(accesses: VulkanAccess) -> String {
    const NAMED: [(VulkanAccess, &str); 17] = [
        (VulkanAccess::SHADER_READ, "SHADER_READ"),
        (VulkanAccess::SHADER_SAMPLED_READ, "SAMPLED_READ"),
        (VulkanAccess::SHADER_STORAGE_READ, "STORAGE_READ"),
        (VulkanAccess::SHADER_STORAGE_WRITE, "STORAGE_WRITE"),
        (VulkanAccess::VERTEX_ATTRIBUTE_READ, "VERTEX_ATTRIBUTE_READ"),
        (VulkanAccess::INDEX_READ, "INDEX_READ"),
        (VulkanAccess::COLOR_ATTACHMENT_READ, "COLOR_READ"),
        (VulkanAccess::COLOR_ATTACHMENT_WRITE, "COLOR_WRITE"),
        (VulkanAccess::DEPTH_STENCIL_ATTACHMENT_READ, "DEPTH_READ"),
        (VulkanAccess::DEPTH_STENCIL_ATTACHMENT_WRITE, "DEPTH_WRITE"),
        (VulkanAccess::ACCELERATION_STRUCTURE_READ, "STRUCTURE_READ"),
        (
            VulkanAccess::ACCELERATION_STRUCTURE_WRITE,
            "STRUCTURE_WRITE",
        ),
        (VulkanAccess::TRANSFER_READ, "TRANSFER_READ"),
        (VulkanAccess::TRANSFER_WRITE, "TRANSFER_WRITE"),
        (VulkanAccess::HOST_READ, "HOST_READ"),
        (VulkanAccess::MEMORY_READ, "MEMORY_READ"),
        (VulkanAccess::MEMORY_WRITE, "MEMORY_WRITE"),
    ];
    names_of(accesses.0, &NAMED.map(|(access, name)| (access.0, name)))
}

/// The names `named` gives the bits of `bits`, every bit left over in hex.
fn names_of(bits: u64, named: &[(u64, &str)]) -> String {
    let mut left = bits;
    let mut names = Vec::new();
    for (flag, name) in named {
        if left & flag == *flag && *flag != 0 {
            names.push((*name).to_owned());
            left &= !flag;
        }
    }
    if left != 0 {
        names.push(format!("{left:#x}"));
    }
    if names.is_empty() {
        "NONE".to_owned()
    } else {
        names.join("|")
    }
}

/// `side` as `STAGES:ACCESSES`.
fn side_named(side: StagesAndAccesses) -> String {
    format!(
        "{}:{}",
        stage_names(side.stages),
        access_names(side.accesses)
    )
}

/// The name of `layout`.
fn layout_name(layout: VulkanLayout) -> &'static str {
    match layout {
        VulkanLayout::UNDEFINED => "UNDEFINED",
        VulkanLayout::GENERAL => "GENERAL",
        VulkanLayout::COLOR_ATTACHMENT_OPTIMAL => "COLOR",
        VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL => "DEPTH",
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL => "READ_ONLY",
        VulkanLayout::TRANSFER_SRC_OPTIMAL => "TRANSFER_SRC",
        VulkanLayout::TRANSFER_DST_OPTIMAL => "TRANSFER_DST",
        _ => "OTHER",
    }
}

/// Each barrier of `batch`, one line each, for a golden list.
fn lines_of(batch: &BarrierBatch) -> Vec<String> {
    let mut lines: Vec<String> = batch
        .images
        .iter()
        .map(|image| {
            let layouts = if image.old_layout == image.new_layout {
                format!("in {}", layout_name(image.new_layout))
            } else {
                format!(
                    "{} -> {}",
                    layout_name(image.old_layout),
                    layout_name(image.new_layout)
                )
            };
            format!(
                "image {} levels {:?} layers {:?} {layouts}: {} -> {}",
                image.image,
                image.levels,
                image.layers,
                side_named(image.src),
                side_named(image.dst)
            )
        })
        .collect();
    lines.extend(batch.buffers.iter().map(|buffer| {
        format!(
            "buffer {}: {} -> {}",
            buffer.buffer,
            side_named(buffer.src),
            side_named(buffer.dst)
        )
    }));
    lines
}

/// Every barrier `graph` compiles to, by the pass it comes before, then the
/// closing barriers, for a golden list.
fn golden_lines_of(graph: &RenderGraphOfOneCompile) -> Vec<String> {
    let compiled = super::compile_the_render_graph(graph)
        .unwrap_or_else(|refused| panic!("the graph is refused: {refused:?}"));
    // By each resource's key, which is all a recording names it by.
    let lines_of = |planned: &GraphBarrierBatch| {
        let mut batch = BarrierBatch::default();
        planned.rename_into(&mut batch, |place| graph.resources[*place].key.handle());
        lines_of(&batch)
    };
    let mut lines = Vec::new();
    for (position, batch) in compiled.barriers_before.iter().enumerate() {
        let name = &graph.passes[compiled.order[position]].name;
        lines.extend(
            lines_of(batch)
                .into_iter()
                .map(|line| format!("before {name}: {line}")),
        );
    }
    lines.extend(
        lines_of(&compiled.closing_barriers)
            .into_iter()
            .map(|line| format!("closing: {line}")),
    );
    lines
}

/// What `refused`, the refusal of `graph`, says, its resource named as
/// `graph` names it.
fn said_of(graph: &RenderGraphOfOneCompile, refused: RenderGraphRefused) -> String {
    refused
        .why
        .said_of(&graph.resources[refused.why.resource].name)
}
