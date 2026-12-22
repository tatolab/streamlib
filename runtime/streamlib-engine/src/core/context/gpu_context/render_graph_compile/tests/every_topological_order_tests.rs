// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Graphs drawn at random, each compiled in every order its dependencies
//! allow and checked against the reference: whatever order the passes run
//! in, no access races, none finds a layout it does not need, and each
//! resource ends as what follows the graph reads it.

use streamlib_consumer_rhi::VulkanLayout;

use super::super::{
    AfterTheGraph, GraphAccess, GraphAccessKind, GraphPassKind, GraphResource, GraphResourceKey,
    PassOfTheGraph, RenderGraphOfOneCompile, SubresourceState, SubresourcesWritten, TargetLoad,
    TargetStore, compile_the_render_graph, compile_the_render_graph_in_order,
    dependencies_between_the_passes, keeps_every_dependency,
};
use super::RASTER;
use super::reference_checker::{
    check_against_the_reference, check_one_graph_after_another, reads_what_nothing_wrote,
    subresources_named,
};
use crate::core::context::gpu_context::pass_declaration::DependencyOver;
use crate::vulkan::rhi::{ImageAspect, StagesAndAccesses, VulkanAccess, VulkanStage};

/// A xorshift generator: the same graphs every run, no crate needed.
struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    fn one_in(&mut self, odds: u64) -> bool {
        self.below(odds) == 0
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u64) as usize]
    }
}

const COLOR_IMAGES: usize = 4;
const DEPTH_IMAGE: usize = COLOR_IMAGES;
const BUFFERS: usize = 2;

fn random_entry(random: &mut Xorshift, is_an_image: bool, aspect: ImageAspect) -> SubresourceState {
    let layouts: &[VulkanLayout] = match (is_an_image, aspect) {
        (false, _) => &[VulkanLayout::UNDEFINED],
        (true, ImageAspect::Depth) => &[VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL],
        (true, ImageAspect::Color) => &[
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            VulkanLayout::GENERAL,
            VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
            VulkanLayout::TRANSFER_DST_OPTIMAL,
        ],
    };
    let layout = random.pick(layouts);
    match random.below(4) {
        0 if is_an_image => SubresourceState::never_written(),
        0 | 1 => SubresourceState::visible_to_every_later_command(layout),
        2 => SubresourceState::written_in(
            layout,
            StagesAndAccesses::of(
                VulkanStage::COMPUTE_SHADER,
                VulkanAccess::SHADER_STORAGE_WRITE,
            ),
        ),
        _ => SubresourceState::visible_to(
            layout,
            StagesAndAccesses::of(
                VulkanStage::FRAGMENT_SHADER,
                VulkanAccess::SHADER_SAMPLED_READ,
            ),
        ),
    }
}

fn random_resources(random: &mut Xorshift) -> Vec<GraphResource> {
    let mut resources = Vec::new();
    for index in 0..COLOR_IMAGES {
        let mip_levels = 1 + random.below(3) as u32;
        let array_layers = 1 + random.below(2) as u32;
        resources.push(GraphResource {
            key: GraphResourceKey::Image(100 + index as u64),
            name: format!("image {index}"),
            mip_levels,
            array_layers,
            aspect: ImageAspect::Color,
            written_before: SubresourcesWritten::default(),
            entry: random_entry(random, true, ImageAspect::Color),
            rests_in: random.pick(&[
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                VulkanLayout::GENERAL,
            ]),
            after_the_graph: random.pick(&[
                AfterTheGraph::KeptAsLeft,
                AfterTheGraph::LeftForLaterReaders,
                AfterTheGraph::HeldForThePassesAlone,
                AfterTheGraph::LeftInTheLayoutItEnteredIn,
            ]),
        });
    }
    resources.push(GraphResource {
        key: GraphResourceKey::Image(200),
        name: "depth".to_owned(),
        mip_levels: 1,
        array_layers: 1,
        aspect: ImageAspect::Depth,
        written_before: SubresourcesWritten::default(),
        entry: if random.one_in(2) {
            SubresourceState::never_written()
        } else {
            random_entry(random, true, ImageAspect::Depth)
        },
        rests_in: VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
        after_the_graph: AfterTheGraph::KeptAsLeft,
    });
    for index in 0..BUFFERS {
        resources.push(GraphResource {
            key: GraphResourceKey::Buffer(300 + index as u64),
            name: format!("buffer {index}"),
            mip_levels: 1,
            array_layers: 1,
            aspect: ImageAspect::Color,
            written_before: SubresourcesWritten::default(),
            entry: random_entry(random, false, ImageAspect::Color),
            rests_in: VulkanLayout::UNDEFINED,
            after_the_graph: random.pick(&[
                AfterTheGraph::KeptAsLeft,
                AfterTheGraph::LeftForLaterReaders,
            ]),
        });
    }
    resources
}

/// Every level of every layer of `resource`.
fn whole(
    resource: usize,
    resources: &[GraphResource],
    kind: GraphAccessKind,
    stages: VulkanStage,
) -> GraphAccess {
    GraphAccess {
        resource,
        kind,
        shader_stages: stages,
        levels: 0..resources[resource].mip_levels,
        layers: 0..resources[resource].array_layers,
        leaves_texels_alone: false,
        volume_slice: None,
    }
}

/// Level 0 of layer 0 of `resource`.
fn first(resource: usize, kind: GraphAccessKind, stages: VulkanStage) -> GraphAccess {
    GraphAccess {
        resource,
        kind,
        shader_stages: stages,
        levels: 0..1,
        layers: 0..1,
        leaves_texels_alone: false,
        volume_slice: None,
    }
}

/// Distinct color images, `count` of them, in a random order.
fn distinct_images(random: &mut Xorshift, count: usize) -> Vec<usize> {
    let mut images: Vec<usize> = (0..COLOR_IMAGES).collect();
    for index in (1..images.len()).rev() {
        images.swap(index, random.below(index as u64 + 1) as usize);
    }
    images.truncate(count);
    images
}

fn random_pass(
    random: &mut Xorshift,
    resources: &[GraphResource],
    number: usize,
) -> PassOfTheGraph {
    let name = format!("pass {number}");
    let fragment = VulkanStage::FRAGMENT_SHADER;
    let compute = VulkanStage::COMPUTE_SHADER;
    let buffer = COLOR_IMAGES + 1 + random.below(BUFFERS as u64) as usize;
    let storage = |random: &mut Xorshift| {
        let reads = random.one_in(2);
        GraphAccessKind::StorageBuffer {
            reads,
            writes: !reads || random.one_in(2),
        }
    };
    let load = |random: &mut Xorshift| {
        random.pick(&[TargetLoad::Clear, TargetLoad::Keep, TargetLoad::DontCare])
    };
    let store = |random: &mut Xorshift| random.pick(&[TargetStore::Keep, TargetStore::Discard]);
    let (kind, accesses) = match random.below(5) {
        0 => {
            let images = distinct_images(random, 2);
            let mut accesses = vec![
                whole(images[0], resources, GraphAccessKind::SampledRead, fragment),
                GraphAccess {
                    leaves_texels_alone: random.one_in(2),
                    ..first(
                        images[1],
                        GraphAccessKind::ColorTarget {
                            load: load(random),
                            store: store(random),
                        },
                        VulkanStage::NONE,
                    )
                },
            ];
            if random.one_in(2) {
                let kind = if random.one_in(2) {
                    GraphAccessKind::DepthTargetOnlyTested
                } else {
                    GraphAccessKind::DepthTarget {
                        load: load(random),
                        store: store(random),
                    }
                };
                accesses.push(first(DEPTH_IMAGE, kind, VulkanStage::NONE));
            } else if random.one_in(2) {
                accesses.push(first(DEPTH_IMAGE, GraphAccessKind::SampledRead, fragment));
            }
            if random.one_in(2) {
                accesses.push(first(
                    buffer,
                    random.pick(&[GraphAccessKind::VertexBuffer, GraphAccessKind::IndexBuffer]),
                    VulkanStage::NONE,
                ));
            } else if random.one_in(2) {
                accesses.push(first(
                    buffer,
                    storage(random),
                    VulkanStage::VERTEX_SHADER | fragment,
                ));
            }
            (RASTER, accesses)
        }
        1 => {
            let images = distinct_images(random, 2);
            let reads = random.one_in(2);
            let written = &resources[images[1]];
            let mut accesses = vec![
                whole(images[0], resources, GraphAccessKind::SampledRead, compute),
                GraphAccess {
                    resource: images[1],
                    kind: GraphAccessKind::StorageImage {
                        reads,
                        writes: true,
                    },
                    shader_stages: compute,
                    levels: 0..1,
                    layers: 0..written.array_layers,
                    leaves_texels_alone: false,
                    volume_slice: None,
                },
            ];
            if random.one_in(2) {
                accesses.push(first(buffer, storage(random), compute));
            }
            (GraphPassKind::Compute, accesses)
        }
        2 => {
            let images = distinct_images(random, 2);
            (
                GraphPassKind::Copy,
                vec![
                    first(
                        images[0],
                        GraphAccessKind::TransferSource,
                        VulkanStage::NONE,
                    ),
                    first(
                        images[1],
                        GraphAccessKind::TransferDestination { discards: false },
                        VulkanStage::NONE,
                    ),
                ],
            )
        }
        3 => {
            let image = distinct_images(random, 1)[0];
            let resource = &resources[image];
            if resource.mip_levels < 2 {
                (
                    GraphPassKind::Clear,
                    vec![whole(
                        image,
                        resources,
                        GraphAccessKind::TransferDestination { discards: true },
                        VulkanStage::NONE,
                    )],
                )
            } else {
                let layers = 0..resource.array_layers;
                (
                    GraphPassKind::MipChainFill,
                    vec![
                        GraphAccess {
                            resource: image,
                            kind: GraphAccessKind::TransferSource,
                            shader_stages: VulkanStage::NONE,
                            levels: 0..1,
                            layers: layers.clone(),
                            leaves_texels_alone: false,
                            volume_slice: None,
                        },
                        GraphAccess {
                            resource: image,
                            kind: GraphAccessKind::TransferDestination { discards: true },
                            shader_stages: VulkanStage::NONE,
                            levels: 1..resource.mip_levels,
                            layers,
                            leaves_texels_alone: false,
                            volume_slice: None,
                        },
                    ],
                )
            }
        }
        _ => {
            let image = distinct_images(random, 1)[0];
            (
                GraphPassKind::Clear,
                vec![whole(
                    image,
                    resources,
                    GraphAccessKind::TransferDestination { discards: true },
                    VulkanStage::NONE,
                )],
            )
        }
    };
    PassOfTheGraph {
        name,
        kind,
        accesses,
    }
}

/// `count` passes, a third of them drawing over what an earlier draw drew.
fn random_passes(
    random: &mut Xorshift,
    resources: &[GraphResource],
    count: usize,
) -> Vec<PassOfTheGraph> {
    let mut passes: Vec<PassOfTheGraph> = Vec::new();
    for number in 0..count {
        let drawn: Vec<usize> = (0..passes.len())
            .filter(|pass| passes[*pass].kind == RASTER)
            .collect();
        let pass = if !drawn.is_empty() && random.one_in(3) {
            let earlier = &passes[random.pick(&drawn)];
            draw_over(random, resources, earlier, number)
        } else {
            random_pass(random, resources, number)
        };
        passes.push(pass);
    }
    passes
}

/// A draw keeping each target `earlier` drew into, sampling at random one
/// image that is none of them.
fn draw_over(
    random: &mut Xorshift,
    resources: &[GraphResource],
    earlier: &PassOfTheGraph,
    number: usize,
) -> PassOfTheGraph {
    let mut accesses: Vec<GraphAccess> = earlier
        .accesses
        .iter()
        .filter_map(|access| {
            let (load, store) = (TargetLoad::Keep, TargetStore::Keep);
            let kind = match access.kind {
                GraphAccessKind::ColorTarget { .. } => GraphAccessKind::ColorTarget { load, store },
                GraphAccessKind::DepthTarget { .. } | GraphAccessKind::DepthTargetOnlyTested => {
                    if random.one_in(2) {
                        GraphAccessKind::DepthTargetOnlyTested
                    } else {
                        GraphAccessKind::DepthTarget { load, store }
                    }
                }
                _ => return None,
            };
            Some(GraphAccess {
                kind,
                ..access.clone()
            })
        })
        .collect();
    let sampled = random.below(COLOR_IMAGES as u64) as usize;
    if accesses.iter().all(|target| target.resource != sampled) {
        accesses.push(whole(
            sampled,
            resources,
            GraphAccessKind::SampledRead,
            VulkanStage::FRAGMENT_SHADER,
        ));
    }
    PassOfTheGraph {
        name: format!("pass {number}, over {}", earlier.name),
        kind: RASTER,
        accesses,
    }
}

/// Every order of `pass_count` passes `dependencies` allow, the first
/// `limit` of them.
fn every_order(
    pass_count: usize,
    dependencies: &[DependencyOver<usize>],
    limit: usize,
) -> Vec<Vec<usize>> {
    fn extend(
        order: &mut Vec<usize>,
        placed: &mut [bool],
        must_follow: &[Vec<usize>],
        orders: &mut Vec<Vec<usize>>,
        limit: usize,
    ) {
        if orders.len() >= limit {
            return;
        }
        if order.len() == placed.len() {
            orders.push(order.clone());
            return;
        }
        for pass in 0..placed.len() {
            if !placed[pass] && must_follow[pass].iter().all(|earlier| placed[*earlier]) {
                placed[pass] = true;
                order.push(pass);
                extend(order, placed, must_follow, orders, limit);
                order.pop();
                placed[pass] = false;
            }
        }
    }
    let mut must_follow = vec![Vec::new(); pass_count];
    for dependency in dependencies {
        must_follow[dependency.to.value() as usize].push(dependency.from.value() as usize);
    }
    let mut orders = Vec::new();
    extend(
        &mut Vec::new(),
        &mut vec![false; pass_count],
        &must_follow,
        &mut orders,
        limit,
    );
    orders
}

#[test]
fn every_order_a_random_graph_allows_compiles_to_barriers_the_reference_finds_sound() {
    let mut random = Xorshift(0x9e37_79b9_7f4a_7c15);
    let mut orders_checked = 0;
    let mut orders_refused = 0;
    for graph_number in 0..600 {
        let resources = random_resources(&mut random);
        let pass_count = 2 + random.below(5) as usize;
        let passes = random_passes(&mut random, &resources, pass_count);
        let graph = RenderGraphOfOneCompile { resources, passes };
        let dependencies = dependencies_between_the_passes(&graph);
        let declared: Vec<usize> = (0..pass_count).collect();
        assert!(
            keeps_every_dependency(pass_count, &dependencies, &declared),
            "graph {graph_number}: the declared order breaks a dependency"
        );
        for order in every_order(pass_count, &dependencies, 120) {
            assert!(keeps_every_dependency(pass_count, &dependencies, &order));
            orders_checked += 1;
            match compile_the_render_graph_in_order(&graph, &order) {
                Ok(compiled) => {
                    if let Err(why) = check_against_the_reference(&graph, &compiled) {
                        panic!(
                            "graph {graph_number} in order {order:?} is unsound: {why}\n{graph:#?}\n{compiled:#?}"
                        );
                    }
                }
                Err(refused) => {
                    assert!(
                        reads_what_nothing_wrote(&graph, &order),
                        "graph {graph_number} in order {order:?} is refused for nothing: {refused:?}"
                    );
                    orders_refused += 1;
                }
            }
        }
    }
    assert!(
        orders_checked > 3000,
        "only {orders_checked} orders were checked"
    );
    assert!(
        orders_refused < orders_checked / 2,
        "{orders_refused} of {orders_checked} orders were refused"
    );
}

#[test]
fn an_order_that_breaks_a_dependency_is_found_breaking_it() {
    let mut random = Xorshift(7);
    let resources = random_resources(&mut random);
    let graph = RenderGraphOfOneCompile {
        passes: vec![
            PassOfTheGraph {
                name: "writes".to_owned(),
                kind: GraphPassKind::Clear,
                accesses: vec![whole(
                    0,
                    &resources,
                    GraphAccessKind::TransferDestination { discards: true },
                    VulkanStage::NONE,
                )],
            },
            PassOfTheGraph {
                name: "reads".to_owned(),
                kind: GraphPassKind::Compute,
                accesses: vec![whole(
                    0,
                    &resources,
                    GraphAccessKind::SampledRead,
                    VulkanStage::COMPUTE_SHADER,
                )],
            },
        ],
        resources,
    };
    let dependencies = dependencies_between_the_passes(&graph);
    assert!(keeps_every_dependency(2, &dependencies, &[0, 1]));
    assert!(!keeps_every_dependency(2, &dependencies, &[1, 0]));
}

#[test]
fn a_graph_entering_in_the_states_an_earlier_one_left_is_sound_after_it_and_its_readers() {
    let mut random = Xorshift(0xd1b5_4a32_d192_ed03);
    let mut pairs_checked = 0;
    for pair in 0..1500 {
        let up_to_four_passes = |random: &mut Xorshift, resources: &[GraphResource]| {
            let count = 1 + random.below(4) as usize;
            random_passes(random, resources, count)
        };
        let resources = random_resources(&mut random);
        let earlier_graph = RenderGraphOfOneCompile {
            passes: up_to_four_passes(&mut random, &resources),
            resources,
        };
        let Ok(earlier) = compile_the_render_graph(&earlier_graph) else {
            continue;
        };
        let mut resources = earlier_graph.resources.clone();
        for (resource, (left, written)) in resources
            .iter_mut()
            .zip(earlier.states_left.iter().zip(&earlier.written_after))
        {
            resource.entry = *left;
            resource.written_before = written.clone();
        }
        let later_graph = RenderGraphOfOneCompile {
            passes: up_to_four_passes(&mut random, &resources),
            resources,
        };
        let Ok(later) = compile_the_render_graph(&later_graph) else {
            continue;
        };
        pairs_checked += 1;
        if let Err(why) =
            check_one_graph_after_another((&earlier_graph, &earlier), (&later_graph, &later))
        {
            panic!(
                "pair {pair} is unsound: {why}\n{earlier_graph:#?}\n{earlier:#?}\n{later_graph:#?}\n{later:#?}"
            );
        }
    }
    assert!(
        pairs_checked > 500,
        "only {pairs_checked} pairs were checked"
    );
}

/// `pass` sampling again, where it samples an image whole: the whole of it in
/// another stage, or one level of one layer of it, up to three times over.
fn with_samples_repeated(
    random: &mut Xorshift,
    resources: &[GraphResource],
    mut pass: PassOfTheGraph,
) -> PassOfTheGraph {
    let Some(sampled) = pass
        .accesses
        .first()
        .filter(|access| access.kind == GraphAccessKind::SampledRead)
        .cloned()
    else {
        return pass;
    };
    let resource = &resources[sampled.resource];
    for _ in 0..random.below(4) {
        let again = if random.one_in(2) {
            GraphAccess {
                shader_stages: random.pick(&[VulkanStage::VERTEX_SHADER, sampled.shader_stages]),
                ..sampled.clone()
            }
        } else {
            let level = random.below(u64::from(resource.mip_levels)) as u32;
            let layer = random.below(u64::from(resource.array_layers)) as u32;
            GraphAccess {
                levels: level..level + 1,
                layers: layer..layer + 1,
                ..sampled.clone()
            }
        };
        pass.accesses.insert(random.below(2) as usize, again);
    }
    pass
}

/// `graph` with every access of several levels or layers made one access of
/// each, but for the mip-chain fills, whose source and levels filled are read
/// off their two accesses.
fn naming_each_subresource_apart(graph: &RenderGraphOfOneCompile) -> RenderGraphOfOneCompile {
    let mut apart = graph.clone();
    for pass in &mut apart.passes {
        if pass.kind == GraphPassKind::MipChainFill {
            continue;
        }
        pass.accesses = pass
            .accesses
            .iter()
            .flat_map(|access| {
                access
                    .subresources_of(&graph.resources[access.resource])
                    .map(|(layer, level)| GraphAccess {
                        levels: level..level + 1,
                        layers: layer..layer + 1,
                        ..access.clone()
                    })
            })
            .collect();
    }
    apart
}

/// Whether a pass of `graph` samples the whole of an image of more than one
/// level or layer, and part of it again.
fn samples_an_image_whole_and_in_part(graph: &RenderGraphOfOneCompile) -> bool {
    graph.passes.iter().any(|pass| {
        let names = |access: &GraphAccess| {
            access
                .subresources_of(&graph.resources[access.resource])
                .count()
        };
        pass.accesses.iter().any(|whole| {
            pass.accesses.iter().any(|part| {
                (whole.resource, whole.kind) == (part.resource, part.kind)
                    && names(whole) == graph.resources[whole.resource].subresource_count()
                    && names(part) < names(whole)
            })
        })
    })
}

/// An image's state is kept once while its passes name all of it, and the
/// plan is the one keeping it for every level and layer makes.
#[test]
fn an_image_named_whole_compiles_as_one_named_level_by_level_does() {
    let mut random = Xorshift(0x2545_f491_4f6c_dd1d);
    let mut graphs_compiled = 0;
    let mut graphs_mixing_whole_and_part = 0;
    for graph_number in 0..4000 {
        let resources = random_resources(&mut random);
        let pass_count = 2 + random.below(6) as usize;
        let passes = random_passes(&mut random, &resources, pass_count)
            .into_iter()
            .map(|pass| with_samples_repeated(&mut random, &resources, pass))
            .collect();
        let graph = RenderGraphOfOneCompile { resources, passes };

        let compiled = compile_the_render_graph(&graph);

        assert_eq!(
            compiled,
            compile_the_render_graph(&naming_each_subresource_apart(&graph)),
            "graph {graph_number} compiles otherwise named level by level\n{graph:#?}"
        );
        let Ok(compiled) = compiled else {
            continue;
        };
        if let Err(why) = check_against_the_reference(&graph, &compiled) {
            panic!("graph {graph_number} is unsound: {why}\n{graph:#?}\n{compiled:#?}");
        }
        graphs_compiled += 1;
        graphs_mixing_whole_and_part += usize::from(samples_an_image_whole_and_in_part(&graph));
    }
    assert!(
        graphs_compiled > 2000 && graphs_mixing_whole_and_part > 500,
        "only {graphs_compiled} graphs compiled, {graphs_mixing_whole_and_part} of them naming an \
         image whole and in part"
    );
}

/// Whether `order` runs the passes it names of `graph` as the dependencies
/// between them alone allow, the rest gone from the graph.
fn the_passes_run_keep_every_dependency_between_them(
    graph: &RenderGraphOfOneCompile,
    order: &[usize],
) -> bool {
    let mut declared = order.to_vec();
    declared.sort_unstable();
    let of_those_run = RenderGraphOfOneCompile {
        resources: graph.resources.clone(),
        passes: declared
            .iter()
            .map(|pass| graph.passes[*pass].clone())
            .collect(),
    };
    let places: Vec<usize> = order
        .iter()
        .filter_map(|pass| declared.binary_search(pass).ok())
        .collect();
    keeps_every_dependency(
        declared.len(),
        &dependencies_between_the_passes(&of_those_run),
        &places,
    )
}

/// A write of a pass of `graph` that `order` leaves out into what is there
/// once the graph is done, or which a pass `order` runs reads, followed
/// forwards from the write through the passes as declared.
fn a_culled_write_something_reads(
    graph: &RenderGraphOfOneCompile,
    order: &[usize],
) -> Option<String> {
    let scopes_of = |pass: usize, wanted| {
        graph.passes[pass]
            .accesses
            .iter()
            .map(|access| subresources_named(graph, access))
            .filter(move |(_, keys)| keys.contains(&wanted))
            .map(|(scope, _)| scope)
    };
    for culled in (0..graph.passes.len()).filter(|pass| !order.contains(pass)) {
        for access in &graph.passes[culled].accesses {
            let (scope, written) = subresources_named(graph, access);
            if !scope.writes_anything() {
                continue;
            }
            let resource = &graph.resources[access.resource];
            if resource.after_the_graph != AfterTheGraph::HeldForThePassesAlone {
                return Some(format!(
                    "culled {culled} wrote {}, which is kept",
                    resource.name
                ));
            }
            for key in written {
                let mut run_after = (culled + 1..graph.passes.len())
                    .filter(|pass| order.contains(pass))
                    .filter(|pass| scopes_of(*pass, key).next().is_some());
                let ends_it = run_after.find(|pass| {
                    scopes_of(*pass, key).any(|scope| !scope.reads.is_nothing())
                        || scopes_of(*pass, key).all(|scope| scope.discards)
                });
                if let Some(pass) = ends_it
                    && scopes_of(pass, key).any(|scope| !scope.reads.is_nothing())
                {
                    return Some(format!(
                        "pass {pass} reads {key:?}, which culled {culled} wrote"
                    ));
                }
            }
        }
    }
    None
}

/// A graph compiled in its declared order may still move a draw up to join
/// the scope of one it draws over, and leave out a pass nothing reads.
///
/// Fail-without-fix: let a draw move up past a pass that writes what it reads,
/// or cull a pass whose writes a later one reads, and a pass reads other than
/// it does as declared.
#[test]
fn draws_moved_up_and_passes_culled_leave_the_rest_reading_what_they_read_as_declared() {
    let mut random = Xorshift(0x2545_f491_4f6c_dd1d);
    let mut culled = 0;
    let mut moved_up = 0;
    let mut joined = 0;
    for graph_number in 0..3000 {
        let resources = random_resources(&mut random);
        let pass_count = 2 + random.below(6) as usize;
        let passes = random_passes(&mut random, &resources, pass_count);
        let graph = RenderGraphOfOneCompile { resources, passes };
        let Ok(compiled) = compile_the_render_graph(&graph) else {
            continue;
        };
        if let Err(why) = check_against_the_reference(&graph, &compiled) {
            panic!("graph {graph_number} is unsound: {why}\n{graph:#?}\n{compiled:#?}");
        }
        assert!(
            the_passes_run_keep_every_dependency_between_them(&graph, &compiled.order),
            "graph {graph_number} runs in {:?} against a dependency\n{graph:#?}",
            compiled.order
        );
        if let Some(lost) = a_culled_write_something_reads(&graph, &compiled.order) {
            panic!("graph {graph_number}: {lost}\n{graph:#?}\n{compiled:#?}");
        }
        culled += usize::from(compiled.order.len() < pass_count);
        moved_up += usize::from(!compiled.order.is_sorted());
        joined += compiled
            .rendering_scopes
            .iter()
            .map(|scope| scope.passes.len() - 1)
            .sum::<usize>();
    }
    assert!(
        culled > 100 && moved_up > 50 && joined > 300,
        "only {culled} graphs culled a pass, {moved_up} moved a draw up and {joined} draws \
         joined a scope"
    );
}
