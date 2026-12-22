// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Scene Render's frame, every finish of the picture drawn, as one graph:
//! it compiles, the reference finds it sound, and no barrier waits on more
//! than one access before it.

use std::collections::BTreeMap;

use streamlib_consumer_rhi::VulkanLayout;

use super::super::super::pass_declaration::tests::scene_render_pass_list_fixture::scene_render_pass_list;
use super::super::super::pass_declaration::{
    DeclaredResource, HistoryView, PassList, ResourceAccess, ResourceIndex,
};
use super::super::{
    AfterTheGraph, GraphAccess, GraphPassKind, GraphResource, GraphResourceKey, PassOfTheGraph,
    RenderGraphOfOneCompile, SubresourceState, SubresourcesWritten, compile_the_render_graph,
    dependencies_between_the_passes, keeps_every_dependency, kind_of_the_access, shader_stages_of,
};
use super::reference_checker::check_against_the_reference;
use crate::core::rhi::TextureFormat;
use crate::vulkan::rhi::ImageAspect;

/// How many levels, and how many layers, `list`'s passes name of `resource`.
fn levels_and_layers_named(list: &PassList, resource: ResourceIndex) -> (u32, u32) {
    list.passes()
        .iter()
        .flat_map(|pass| &pass.accesses)
        .filter(|access| access.resource == resource)
        .fold((1, 1), |(levels, layers), access| {
            (
                levels.max(access.subresources.mip_levels.end),
                layers.max(access.subresources.array_layers.end),
            )
        })
}

/// Scene Render's list as a graph: each resource, each view of a temporal
/// history its own, entering as a frame finds it.
fn scene_render_graph() -> RenderGraphOfOneCompile {
    let (list, _) = scene_render_pass_list();
    let mut place_of: BTreeMap<(ResourceIndex, Option<HistoryView>), usize> = BTreeMap::new();
    let mut resources = Vec::new();
    for pass in list.passes() {
        for access in &pass.accesses {
            let key = (access.resource, access.history);
            if place_of.contains_key(&key) {
                continue;
            }
            let declared = list
                .resources()
                .get(access.resource)
                .expect("every access names a declared resource");
            let name = list
                .resources()
                .name_of(access.resource)
                .unwrap_or_default();
            let descriptor = declared.descriptor();
            let is_a_buffer = matches!(
                declared,
                DeclaredResource::Imported(kind)
                    if *kind != super::super::super::pass_declaration::DeclaredResourceKind::Texture
            );
            let aspect = match descriptor.map(|descriptor| descriptor.format) {
                Some(TextureFormat::Depth32Float) => ImageAspect::Depth,
                _ => ImageAspect::Color,
            };
            let entry = match (declared, access.history) {
                (DeclaredResource::Imported(_), _) => {
                    SubresourceState::visible_to_every_later_command(if is_a_buffer {
                        VulkanLayout::UNDEFINED
                    } else {
                        VulkanLayout::SHADER_READ_ONLY_OPTIMAL
                    })
                }
                (_, Some(HistoryView::Previous)) => {
                    SubresourceState::visible_to_every_later_command(
                        VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                    )
                }
                _ => SubresourceState::never_written(),
            };
            // An imported surface declares no shape, so it has the levels and
            // layers the list reads of it.
            let (mip_levels, array_layers) = descriptor.map_or_else(
                || levels_and_layers_named(&list, access.resource),
                |descriptor| (descriptor.mip_level_count, descriptor.array_layer_count),
            );
            let raw = 1000 + place_of.len() as u64;
            place_of.insert(key, resources.len());
            resources.push(GraphResource {
                key: if is_a_buffer {
                    GraphResourceKey::Buffer(raw)
                } else {
                    GraphResourceKey::Image(raw)
                },
                name: name.to_owned(),
                mip_levels,
                array_layers,
                aspect,
                written_before: SubresourcesWritten::default(),
                entry,
                rests_in: VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                after_the_graph: match declared {
                    DeclaredResource::Exported(_) => AfterTheGraph::LeftForLaterReaders,
                    DeclaredResource::Transient(_) => AfterTheGraph::HeldForThePassesAlone,
                    _ => AfterTheGraph::KeptAsLeft,
                },
            });
        }
    }
    let passes = passes_of_a_list(&list, |access| place_of[&(access.resource, access.history)]);
    RenderGraphOfOneCompile { resources, passes }
}

/// Every pass of `list` as passes of the graph, each access naming the
/// resource `resource_of` places it at among the graph's.
fn passes_of_a_list(
    list: &PassList,
    resource_of: impl Fn(&ResourceAccess) -> usize,
) -> Vec<PassOfTheGraph> {
    list.passes()
        .iter()
        .map(|pass| {
            let kind = GraphPassKind::of_the_declared(&pass.kind);
            PassOfTheGraph {
                name: pass.name.clone(),
                kind,
                accesses: pass
                    .accesses
                    .iter()
                    .map(|access| GraphAccess {
                        resource: resource_of(access),
                        kind: kind_of_the_access(access, kind),
                        shader_stages: shader_stages_of(access.stages),
                        levels: access.subresources.mip_levels.clone(),
                        layers: access.subresources.array_layers.clone(),
                        leaves_texels_alone: false,
                        volume_slice: None,
                    })
                    .collect(),
            }
        })
        .collect()
}

#[test]
fn scene_render_compiles_to_barriers_the_reference_finds_sound() {
    let graph = scene_render_graph();
    let dependencies = dependencies_between_the_passes(&graph);
    let declared: Vec<usize> = (0..graph.passes.len()).collect();
    assert!(keeps_every_dependency(
        graph.passes.len(),
        &dependencies,
        &declared
    ));
    let compiled = compile_the_render_graph(&graph).expect("Scene Render's frame compiles");
    check_against_the_reference(&graph, &compiled)
        .unwrap_or_else(|why| panic!("Scene Render's frame is unsound: {why}"));
    let barriers: usize = compiled
        .barriers_before
        .iter()
        .chain([&compiled.closing_barriers])
        .map(|batch| batch.images.len() + batch.buffers.len())
        .sum();
    let accesses: usize = graph.passes.iter().map(|pass| pass.accesses.len()).sum();
    assert!(
        barriers <= accesses,
        "{barriers} barriers for {accesses} accesses: some access is ordered twice"
    );
}
