// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Small graphs and every barrier each compiles to, written out whole: each
//! waits on the stages and accesses that wrote or read what it orders, and
//! makes them visible only where the next access reads.

use streamlib_consumer_rhi::VulkanLayout;

use super::super::pass_order::index_of;
use super::super::{
    AfterTheGraph, AttachmentStart, GraphAccess, GraphAccessKind, GraphPassKind, GraphResource,
    GraphResourceKey, PassOfTheGraph, RenderGraphOfOneCompile, SubresourceState,
    SubresourcesWritten, TargetLoad, compile_the_render_graph, dependencies_between_the_passes,
};
use super::reference_checker::check_against_the_reference;
use super::{
    RASTER, access, buffer, color_image, color_target, copy, depth_target, dispatch, draw,
    golden_lines_of, imported_and_sampled, pass, said_of,
};
use crate::vulkan::rhi::{
    AttachmentStore, ImageAspect, StagesAndAccesses, VulkanAccess, VulkanStage,
};

/// `graph`'s barriers, after checking it against the reference.
fn barriers_of(graph: &RenderGraphOfOneCompile) -> Vec<String> {
    let compiled = compile_the_render_graph(graph).expect("the graph compiles");
    check_against_the_reference(graph, &compiled).expect("the reference finds it sound");
    golden_lines_of(graph)
}

#[test]
fn a_target_drawn_then_sampled_waits_only_on_its_color_writes() {
    let never = SubresourceState::never_written();
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            color_image(1, "first", never, AfterTheGraph::KeptAsLeft),
            color_image(2, "second", never, AfterTheGraph::LeftForLaterReaders),
        ],
        passes: vec![
            draw("draw first", &[], 0, TargetLoad::Clear),
            draw("draw second", &[0], 1, TargetLoad::Clear),
        ],
    };
    assert_eq!(
        barriers_of(&graph),
        [
            "before draw first: image 1 levels 0..1 layers 0..1 UNDEFINED -> COLOR: NONE:NONE -> COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE",
            "before draw second: image 1 levels 0..1 layers 0..1 COLOR -> READ_ONLY: COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE -> FRAGMENT_SHADER:SAMPLED_READ",
            "before draw second: image 2 levels 0..1 layers 0..1 UNDEFINED -> COLOR: NONE:NONE -> COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE",
            "closing: image 2 levels 0..1 layers 0..1 COLOR -> READ_ONLY: COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE -> VERTEX_SHADER|FRAGMENT_SHADER|COMPUTE_SHADER:SAMPLED_READ",
        ]
    );
}

#[test]
fn a_draw_over_what_it_keeps_reads_it_back_as_a_color_target() {
    let drawn = SubresourceState::written_in(
        VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        StagesAndAccesses::of(
            VulkanStage::COLOR_ATTACHMENT_OUTPUT,
            VulkanAccess::COLOR_ATTACHMENT_WRITE,
        ),
    );
    let graph = RenderGraphOfOneCompile {
        resources: vec![color_image(1, "kept", drawn, AfterTheGraph::KeptAsLeft)],
        passes: vec![draw("draw over", &[], 0, TargetLoad::Keep)],
    };
    assert_eq!(
        barriers_of(&graph),
        [
            "before draw over: image 1 levels 0..1 layers 0..1 in COLOR: COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE -> COLOR_ATTACHMENT_OUTPUT:COLOR_READ|COLOR_WRITE",
        ]
    );
}

/// A cleared target's barrier forgets what the image held, except where the
/// draw does not reach all of it: a volume's other slices are of the one
/// layer its image has, so they keep what they hold only if it moves from the
/// layout it is in.
#[test]
fn a_cleared_target_a_draw_reaches_only_part_of_keeps_the_rest() {
    let clear_a_slice = |name| {
        let mut draw = draw(name, &[], 0, TargetLoad::Clear);
        draw.accesses[0].leaves_texels_alone = true;
        draw
    };
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            color_image(
                1,
                "volume",
                SubresourceState::never_written(),
                AfterTheGraph::KeptAsLeft,
            ),
            color_image(
                2,
                "picture",
                SubresourceState::never_written(),
                AfterTheGraph::KeptAsLeft,
            ),
        ],
        passes: vec![
            clear_a_slice("paint a slice"),
            draw("sample the volume", &[0], 1, TargetLoad::Clear),
            clear_a_slice("paint another"),
        ],
    };
    assert_eq!(
        barriers_of(&graph),
        [
            "before paint a slice: image 1 levels 0..1 layers 0..1 UNDEFINED -> COLOR: NONE:NONE -> COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE",
            "before sample the volume: image 1 levels 0..1 layers 0..1 COLOR -> READ_ONLY: COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE -> FRAGMENT_SHADER:SAMPLED_READ",
            "before sample the volume: image 2 levels 0..1 layers 0..1 UNDEFINED -> COLOR: NONE:NONE -> COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE",
            "before paint another: image 1 levels 0..1 layers 0..1 READ_ONLY -> COLOR: FRAGMENT_SHADER:NONE -> COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE",
        ]
    );
}

#[test]
fn passes_reading_what_arrived_ready_need_no_barrier() {
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            color_image(
                1,
                "arrived",
                imported_and_sampled(),
                AfterTheGraph::KeptAsLeft,
            ),
            color_image(
                2,
                "also arrived",
                imported_and_sampled(),
                AfterTheGraph::KeptAsLeft,
            ),
        ],
        passes: vec![
            pass(
                "sample in a fragment shader",
                RASTER,
                vec![
                    access(
                        0,
                        GraphAccessKind::SampledRead,
                        VulkanStage::FRAGMENT_SHADER,
                    ),
                    access(
                        1,
                        GraphAccessKind::SampledRead,
                        VulkanStage::FRAGMENT_SHADER,
                    ),
                ],
            ),
            pass(
                "sample in a compute shader",
                GraphPassKind::Compute,
                vec![access(
                    0,
                    GraphAccessKind::SampledRead,
                    VulkanStage::COMPUTE_SHADER,
                )],
            ),
        ],
    };
    assert_eq!(barriers_of(&graph), Vec::<String>::new());
}

#[test]
fn a_storage_image_written_twice_then_sampled_waits_on_compute_alone() {
    let never = SubresourceState::never_written();
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            color_image(1, "scanned", never, AfterTheGraph::KeptAsLeft),
            color_image(2, "blurred", never, AfterTheGraph::KeptAsLeft),
            color_image(
                3,
                "arrived",
                imported_and_sampled(),
                AfterTheGraph::KeptAsLeft,
            ),
        ],
        passes: vec![
            dispatch("scan", &[2], 0),
            dispatch("blur", &[0], 1),
            dispatch("scan again", &[2], 0),
        ],
    };
    assert_eq!(
        barriers_of(&graph),
        [
            "before scan: image 1 levels 0..1 layers 0..1 UNDEFINED -> GENERAL: NONE:NONE -> COMPUTE_SHADER:STORAGE_WRITE",
            "before blur: image 1 levels 0..1 layers 0..1 GENERAL -> READ_ONLY: COMPUTE_SHADER:STORAGE_WRITE -> COMPUTE_SHADER:SAMPLED_READ",
            "before blur: image 2 levels 0..1 layers 0..1 UNDEFINED -> GENERAL: NONE:NONE -> COMPUTE_SHADER:STORAGE_WRITE",
            "before scan again: image 1 levels 0..1 layers 0..1 READ_ONLY -> GENERAL: COMPUTE_SHADER:NONE -> COMPUTE_SHADER:STORAGE_WRITE",
        ]
    );
}

#[test]
fn a_copy_into_an_export_and_a_written_buffer_close_on_their_later_readers() {
    let written = SubresourceState::written_in(
        VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        StagesAndAccesses::of(
            VulkanStage::COLOR_ATTACHMENT_OUTPUT,
            VulkanAccess::COLOR_ATTACHMENT_WRITE,
        ),
    );
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            color_image(1, "drawn", written, AfterTheGraph::KeptAsLeft),
            color_image(
                2,
                "export",
                SubresourceState::never_written(),
                AfterTheGraph::LeftForLaterReaders,
            ),
            buffer(
                3,
                "counts",
                SubresourceState::visible_to_every_later_command(VulkanLayout::UNDEFINED),
                AfterTheGraph::LeftForLaterReaders,
            ),
        ],
        passes: vec![
            copy("copy out", 0, 1),
            pass(
                "count",
                GraphPassKind::Compute,
                vec![
                    access(1, GraphAccessKind::SampledRead, VulkanStage::COMPUTE_SHADER),
                    access(
                        2,
                        GraphAccessKind::StorageBuffer {
                            reads: true,
                            writes: true,
                        },
                        VulkanStage::COMPUTE_SHADER,
                    ),
                ],
            ),
        ],
    };
    assert_eq!(
        barriers_of(&graph),
        [
            "before copy out: image 1 levels 0..1 layers 0..1 COLOR -> TRANSFER_SRC: COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE -> ALL_TRANSFER:TRANSFER_READ",
            "before copy out: image 2 levels 0..1 layers 0..1 UNDEFINED -> TRANSFER_DST: NONE:NONE -> ALL_TRANSFER:TRANSFER_WRITE",
            "before count: image 2 levels 0..1 layers 0..1 TRANSFER_DST -> READ_ONLY: ALL_TRANSFER:TRANSFER_WRITE -> COMPUTE_SHADER:SAMPLED_READ",
            "closing: image 2 levels 0..1 layers 0..1 in READ_ONLY: COMPUTE_SHADER:NONE -> VERTEX_SHADER|FRAGMENT_SHADER|COMPUTE_SHADER:SAMPLED_READ",
            "closing: buffer 3: COMPUTE_SHADER:STORAGE_WRITE -> VERTEX_INPUT|VERTEX_SHADER|FRAGMENT_SHADER|COMPUTE_SHADER|ALL_TRANSFER|HOST:STORAGE_READ|VERTEX_ATTRIBUTE_READ|INDEX_READ|TRANSFER_READ|HOST_READ",
        ]
    );
}

#[test]
fn a_filled_chain_is_sampled_whole_once_its_levels_rest_in_one_layout() {
    let drawn = SubresourceState::written_in(
        VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        StagesAndAccesses::of(
            VulkanStage::COLOR_ATTACHMENT_OUTPUT,
            VulkanAccess::COLOR_ATTACHMENT_WRITE,
        ),
    );
    let chain = GraphResource {
        key: GraphResourceKey::Image(1),
        name: "chain".to_owned(),
        mip_levels: 3,
        array_layers: 1,
        aspect: ImageAspect::Color,
        written_before: SubresourcesWritten::default(),
        entry: drawn,
        rests_in: VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        after_the_graph: AfterTheGraph::KeptAsLeft,
    };
    let whole_chain = |kind| GraphAccess {
        resource: 0,
        kind,
        shader_stages: VulkanStage::FRAGMENT_SHADER,
        levels: 0..3,
        layers: 0..1,
        leaves_texels_alone: false,
        volume_slice: None,
    };
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            chain,
            color_image(
                2,
                "target",
                SubresourceState::never_written(),
                AfterTheGraph::KeptAsLeft,
            ),
        ],
        passes: vec![
            pass(
                "fill",
                GraphPassKind::MipChainFill,
                vec![
                    GraphAccess {
                        levels: 0..1,
                        ..whole_chain(GraphAccessKind::TransferSource)
                    },
                    GraphAccess {
                        levels: 1..3,
                        ..whole_chain(GraphAccessKind::TransferDestination { discards: true })
                    },
                ],
            ),
            pass(
                "sample the chain",
                RASTER,
                vec![
                    whole_chain(GraphAccessKind::SampledRead),
                    access(1, color_target(TargetLoad::DontCare), VulkanStage::NONE),
                ],
            ),
        ],
    };
    assert_eq!(
        barriers_of(&graph),
        [
            "before fill: image 1 levels 0..1 layers 0..1 COLOR -> TRANSFER_SRC: COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE -> ALL_TRANSFER:TRANSFER_READ",
            "before fill: image 1 levels 1..3 layers 0..1 UNDEFINED -> TRANSFER_DST: COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE -> ALL_TRANSFER:TRANSFER_WRITE",
            "before sample the chain: image 1 levels 0..2 layers 0..1 TRANSFER_SRC -> READ_ONLY: ALL_TRANSFER:NONE -> FRAGMENT_SHADER:SAMPLED_READ",
            "before sample the chain: image 1 levels 2..3 layers 0..1 TRANSFER_DST -> READ_ONLY: ALL_TRANSFER:TRANSFER_WRITE -> FRAGMENT_SHADER:SAMPLED_READ",
            "before sample the chain: image 2 levels 0..1 layers 0..1 UNDEFINED -> COLOR: NONE:NONE -> COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE",
        ]
    );
}

#[test]
fn a_depth_target_kept_across_draws_waits_in_the_fragment_tests() {
    let depth = GraphResource {
        key: GraphResourceKey::Image(1),
        name: "depth".to_owned(),
        mip_levels: 1,
        array_layers: 1,
        aspect: ImageAspect::Depth,
        written_before: SubresourcesWritten::default(),
        entry: SubresourceState::never_written(),
        rests_in: VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
        after_the_graph: AfterTheGraph::KeptAsLeft,
    };
    let graph = RenderGraphOfOneCompile {
        resources: vec![depth],
        passes: vec![
            pass(
                "clear and draw",
                RASTER,
                vec![access(
                    0,
                    depth_target(TargetLoad::Clear),
                    VulkanStage::NONE,
                )],
            ),
            pass(
                "draw over a part",
                GraphPassKind::Raster { extent: (32, 32) },
                vec![access(0, depth_target(TargetLoad::Keep), VulkanStage::NONE)],
            ),
        ],
    };
    assert_eq!(
        barriers_of(&graph),
        [
            "before clear and draw: image 1 levels 0..1 layers 0..1 UNDEFINED -> DEPTH: NONE:NONE -> EARLY_FRAGMENT_TESTS|LATE_FRAGMENT_TESTS:DEPTH_READ|DEPTH_WRITE",
            "before draw over a part: image 1 levels 0..1 layers 0..1 in DEPTH: EARLY_FRAGMENT_TESTS|LATE_FRAGMENT_TESTS:DEPTH_WRITE -> EARLY_FRAGMENT_TESTS|LATE_FRAGMENT_TESTS:DEPTH_READ|DEPTH_WRITE",
        ]
    );
}

#[test]
fn a_copy_from_what_nothing_wrote_is_refused_with_the_surface_named() {
    let never = SubresourceState::never_written();
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            color_image(1, "empty", never, AfterTheGraph::KeptAsLeft),
            color_image(2, "landing", never, AfterTheGraph::KeptAsLeft),
        ],
        passes: vec![copy("copy in", 0, 1)],
    };
    let refused = compile_the_render_graph(&graph).expect_err("nothing wrote the source");
    assert_eq!(refused.pass, 0);
    assert_eq!(
        said_of(&graph, refused),
        "surface empty has never been written where the pass reads it, so it holds no pixels to copy"
    );
}

/// Fail-without-fix: give a layout only to what is an image, whatever the
/// access, and a buffer sampled or drawn into compiles.
#[test]
fn a_resource_named_as_the_other_kind_is_refused_by_name() {
    let never = SubresourceState::never_written();
    let refusal_of = |resource: GraphResource, kind| {
        let graph = RenderGraphOfOneCompile {
            resources: vec![resource],
            passes: vec![pass(
                "dispatch",
                GraphPassKind::Compute,
                vec![access(0, kind, VulkanStage::COMPUTE_SHADER)],
            )],
        };
        let refused =
            compile_the_render_graph(&graph).expect_err("the resource is of the other kind");
        said_of(&graph, refused)
    };
    let (reads, writes) = (true, false);
    let load = TargetLoad::Clear;
    for only_of_a_buffer in [
        GraphAccessKind::StorageBuffer { reads, writes },
        GraphAccessKind::VertexBuffer,
        GraphAccessKind::IndexBuffer,
    ] {
        assert_eq!(
            refusal_of(
                color_image(1, "picture", never, AfterTheGraph::KeptAsLeft),
                only_of_a_buffer,
            ),
            "\"picture\" is an image, and the pass names it as a buffer"
        );
    }
    for only_of_an_image in [
        GraphAccessKind::SampledRead,
        GraphAccessKind::StorageImage { reads, writes },
        color_target(load),
        depth_target(load),
    ] {
        assert_eq!(
            refusal_of(
                buffer(2, "values", never, AfterTheGraph::KeptAsLeft),
                only_of_an_image,
            ),
            "\"values\" is a buffer, and the pass names it as an image"
        );
    }
}

/// A pass cannot hold one level in two layouts, whether its accesses name the
/// whole image or part of it; the first level they disagree on is named.
///
/// Fail-without-fix: join what two accesses need without comparing their
/// layouts, and the pass compiles with one of them in the other's layout.
#[test]
fn an_image_a_pass_names_in_two_layouts_is_refused_naming_the_level() {
    let sampled = GraphAccessKind::SampledRead;
    let stored = GraphAccessKind::StorageImage {
        reads: true,
        writes: false,
    };
    let whole = (0..2, 0..2);
    let last_level_of_the_last_layer = (1..2, 1..2);
    for (first, second, level, layer) in [
        (whole.clone(), whole.clone(), 0, 0),
        (whole.clone(), last_level_of_the_last_layer.clone(), 1, 1),
        (last_level_of_the_last_layer.clone(), whole, 1, 1),
        (
            last_level_of_the_last_layer.clone(),
            last_level_of_the_last_layer,
            1,
            1,
        ),
    ] {
        let over = |kind, (levels, layers)| GraphAccess {
            levels,
            layers,
            ..access(0, kind, VulkanStage::COMPUTE_SHADER)
        };
        let graph = RenderGraphOfOneCompile {
            resources: vec![GraphResource {
                mip_levels: 2,
                array_layers: 2,
                ..color_image(
                    1,
                    "picture",
                    SubresourceState::never_written(),
                    AfterTheGraph::KeptAsLeft,
                )
            }],
            passes: vec![
                pass("empty", GraphPassKind::Compute, Vec::new()),
                pass(
                    "dispatch",
                    GraphPassKind::Compute,
                    vec![over(sampled, first), over(stored, second)],
                ),
            ],
        };
        let refused = compile_the_render_graph(&graph).expect_err("one level in two layouts");
        assert_eq!(refused.pass, 1);
        assert_eq!(
            said_of(&graph, refused),
            format!("level {level} of layer {layer} of \"picture\" is named in two layouts")
        );
    }
}

/// Sampling an image nothing wrote moves its layout and writes nothing.
///
/// Fail-without-fix: read whether it holds pixels from its layout, and the
/// copy runs and the kept target loads what no pass drew.
#[test]
fn an_image_only_sampled_so_far_is_still_one_nothing_wrote() {
    let never = SubresourceState::never_written();
    let graph_ending_with = |last: PassOfTheGraph| RenderGraphOfOneCompile {
        resources: vec![
            color_image(1, "sampled", never, AfterTheGraph::KeptAsLeft),
            color_image(2, "drawn", never, AfterTheGraph::KeptAsLeft),
        ],
        passes: vec![draw("sample it", &[0], 1, TargetLoad::Clear), last],
    };
    let refused = compile_the_render_graph(&graph_ending_with(copy("copy it", 0, 1)))
        .expect_err("a draw sampling the source writes nothing into it");
    assert_eq!(refused.pass, 1);
    let kept = compile_the_render_graph(&graph_ending_with(draw(
        "draw over it",
        &[],
        0,
        TargetLoad::Keep,
    )))
    .expect("the graph compiles");
    assert_eq!(
        kept.attachment_starts[1],
        [AttachmentStart::ClearedAsNeverWritten]
    );
}

/// Each level and layer an earlier graph wrote is told apart from those it
/// did not, though one state stands for the image between the two.
///
/// Fail-without-fix: enter the image as written throughout once any of it
/// is, and the draw loads the level nothing wrote and the copy reads it.
#[test]
fn a_level_nothing_wrote_is_still_one_once_an_earlier_graph_wrote_another() {
    let chain_entering = |entry, written_before| GraphResource {
        mip_levels: 2,
        written_before,
        ..color_image(1, "chain", entry, AfterTheGraph::KeptAsLeft)
    };
    let drawn_into = |level: u32, load| {
        pass(
            "draw",
            RASTER,
            vec![GraphAccess {
                levels: level..level + 1,
                ..access(0, color_target(load), VulkanStage::NONE)
            }],
        )
    };
    let earlier = compile_the_render_graph(&RenderGraphOfOneCompile {
        resources: vec![chain_entering(
            SubresourceState::never_written(),
            SubresourcesWritten::default(),
        )],
        passes: vec![drawn_into(0, TargetLoad::Clear)],
    })
    .expect("the graph compiles");
    let later = |passes| RenderGraphOfOneCompile {
        resources: vec![
            chain_entering(earlier.states_left[0], earlier.written_after[0].clone()),
            color_image(
                2,
                "landing",
                SubresourceState::never_written(),
                AfterTheGraph::KeptAsLeft,
            ),
        ],
        passes,
    };

    let kept = compile_the_render_graph(&later(vec![
        drawn_into(0, TargetLoad::Keep),
        drawn_into(1, TargetLoad::Keep),
    ]))
    .expect("the graph compiles");
    assert_eq!(
        kept.attachment_starts,
        [
            [AttachmentStart::Loaded],
            [AttachmentStart::ClearedAsNeverWritten]
        ]
    );
    assert_eq!(
        kept.written_after[0],
        SubresourcesWritten::AsTheirStateSays,
        "the whole chain is written once both levels are"
    );

    let copied_from = |level: u32| {
        let mut copy = copy("copy", 0, 1);
        copy.accesses[0].levels = level..level + 1;
        later(vec![copy])
    };
    compile_the_render_graph(&copied_from(0)).expect("the level the earlier graph drew is copied");
    let of_the_other_level = copied_from(1);
    let refused = compile_the_render_graph(&of_the_other_level).expect_err("nothing wrote level 1");
    assert_eq!(
        said_of(&of_the_other_level, refused),
        "surface chain has never been written where the pass reads it, so it holds no pixels to copy"
    );
}

/// The passes that only test a depth another wrote, and one that samples it,
/// depend on that write alone and not on each other. Between a test and a
/// sample the image changes its layout and nothing is written.
///
/// Fail-without-fix: count a depth target only tested as written, and the
/// second test and the sample wait on the first test.
#[test]
fn passes_that_only_test_or_sample_a_depth_depend_only_on_what_wrote_it() {
    let never = SubresourceState::never_written();
    let into = |target: usize, depth: Option<GraphAccessKind>| {
        let mut accesses = vec![access(
            target,
            color_target(TargetLoad::Clear),
            VulkanStage::NONE,
        )];
        accesses.extend(depth.map(|kind| access(0, kind, VulkanStage::FRAGMENT_SHADER)));
        pass("draw", RASTER, accesses)
    };
    let tests = Some(GraphAccessKind::DepthTargetOnlyTested);
    let image = |handle: u64| color_image(handle, "color", never, AfterTheGraph::KeptAsLeft);
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            GraphResource {
                aspect: ImageAspect::Depth,
                rests_in: VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
                ..color_image(1, "depth", never, AfterTheGraph::KeptAsLeft)
            },
            image(2),
            image(3),
            image(4),
            image(5),
        ],
        passes: vec![
            into(1, Some(depth_target(TargetLoad::Clear))),
            into(2, tests),
            into(3, tests),
            into(4, Some(GraphAccessKind::SampledRead)),
        ],
    };
    let depends: Vec<(usize, usize)> = dependencies_between_the_passes(&graph)
        .iter()
        .map(|edge| (index_of(edge.from), index_of(edge.to)))
        .collect();
    assert_eq!(depends, [(0, 1), (0, 2), (0, 3)]);

    let of_the_depth: Vec<String> = barriers_of(&graph)
        .into_iter()
        .filter(|line| line.contains("image 1 "))
        .map(|line| {
            line.split_once("image 1 ")
                .expect("just matched")
                .1
                .to_owned()
        })
        .collect();
    assert_eq!(
        of_the_depth,
        [
            "levels 0..1 layers 0..1 UNDEFINED -> DEPTH: NONE:NONE -> EARLY_FRAGMENT_TESTS|LATE_FRAGMENT_TESTS:DEPTH_READ|DEPTH_WRITE",
            "levels 0..1 layers 0..1 in DEPTH: EARLY_FRAGMENT_TESTS|LATE_FRAGMENT_TESTS:DEPTH_WRITE -> EARLY_FRAGMENT_TESTS|LATE_FRAGMENT_TESTS:DEPTH_READ",
            "levels 0..1 layers 0..1 DEPTH -> READ_ONLY: EARLY_FRAGMENT_TESTS|LATE_FRAGMENT_TESTS:DEPTH_WRITE -> FRAGMENT_SHADER:SAMPLED_READ",
        ]
    );
}

/// A draw that only tests a depth nothing wrote clears it, so a second one
/// is ordered after that clear and finds it written.
///
/// Fail-without-fix: leave the first one a read, and the two run in either
/// order while one of them clears what the other tests.
#[test]
fn a_draw_that_only_tests_a_depth_nothing_wrote_clears_it_as_a_write() {
    let never = SubresourceState::never_written();
    let testing_into = |target: usize| {
        pass(
            "test",
            RASTER,
            vec![
                access(target, color_target(TargetLoad::Clear), VulkanStage::NONE),
                access(0, GraphAccessKind::DepthTargetOnlyTested, VulkanStage::NONE),
            ],
        )
    };
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            GraphResource {
                aspect: ImageAspect::Depth,
                rests_in: VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
                ..color_image(1, "depth", never, AfterTheGraph::KeptAsLeft)
            },
            color_image(2, "first", never, AfterTheGraph::KeptAsLeft),
            color_image(3, "second", never, AfterTheGraph::KeptAsLeft),
        ],
        passes: vec![testing_into(1), testing_into(2)],
    };
    let compiled = compile_the_render_graph(&graph).expect("the graph compiles");
    check_against_the_reference(&graph, &compiled).expect("the reference finds it sound");
    assert_eq!(
        compiled.attachment_starts,
        [
            [
                AttachmentStart::ClearedToItsValue,
                AttachmentStart::ClearedAsNeverWritten
            ],
            [AttachmentStart::ClearedToItsValue, AttachmentStart::Loaded],
        ]
    );
    let stores: Vec<_> = compiled
        .rendering_scopes
        .iter()
        .map(|scope| scope.stores[1])
        .collect();
    assert_eq!(
        stores,
        [AttachmentStore::Stored, AttachmentStore::LeftAsItWas]
    );
    assert!(!compiled.states_left[0].was_never_written());
}

/// A write of another device or of the host is in no command of this queue:
/// its first reader waits on nothing, and still names a barrier, which makes
/// the write visible to it.
///
/// Fail-without-fix: let the buffer enter as one visible to every later
/// command, and the first read records no barrier.
#[test]
fn what_was_written_outside_every_queue_is_made_visible_waiting_on_nothing() {
    let reads_the_buffer = |name: &str| {
        pass(
            name,
            GraphPassKind::Compute,
            vec![access(
                0,
                GraphAccessKind::StorageBuffer {
                    reads: true,
                    writes: false,
                },
                VulkanStage::COMPUTE_SHADER,
            )],
        )
    };
    let graph = RenderGraphOfOneCompile {
        resources: vec![buffer(
            1,
            "written by another device",
            SubresourceState::written_outside_every_queue(VulkanLayout::UNDEFINED),
            AfterTheGraph::KeptAsLeft,
        )],
        passes: vec![
            reads_the_buffer("first read"),
            reads_the_buffer("second read"),
        ],
    };
    assert_eq!(
        barriers_of(&graph),
        ["before first read: buffer 1: NONE:NONE -> COMPUTE_SHADER:STORAGE_READ"]
    );
}
