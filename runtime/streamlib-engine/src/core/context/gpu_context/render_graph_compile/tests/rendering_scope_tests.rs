// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which draws share a rendering scope, and how each scope's targets start
//! and are stored.

use streamlib_consumer_rhi::VulkanLayout;

use super::super::{
    AfterTheGraph, AttachmentStart, CompiledRenderGraph, GraphAccessKind, GraphPassKind,
    PassOfTheGraph, RenderGraphOfOneCompile, SubresourceState, TargetLoad, TargetStore,
    compile_the_render_graph,
};
use super::reference_checker::check_against_the_reference;
use super::{
    RASTER, access, color_image, color_target, copy, dispatch, draw, golden_lines_of,
    imported_and_sampled,
};
use crate::vulkan::rhi::AttachmentStore::{self, LeftAsItWas, NotStored, Stored};
use crate::vulkan::rhi::{ImageAspect, VulkanStage};

/// Images 1, 2, 3 and so on, each entering as its state says.
fn images(entering: &[(SubresourceState, AfterTheGraph)]) -> Vec<super::super::GraphResource> {
    entering
        .iter()
        .enumerate()
        .map(|(index, (entry, after))| {
            color_image(index as u64 + 1, &format!("image {index}"), *entry, *after)
        })
        .collect()
}

/// `passes` over three images nothing wrote, kept as they are left, compiled
/// and found sound.
fn compiled_over_three_images(
    passes: Vec<PassOfTheGraph>,
) -> (RenderGraphOfOneCompile, CompiledRenderGraph) {
    let kept = (SubresourceState::never_written(), AfterTheGraph::KeptAsLeft);
    compiled(RenderGraphOfOneCompile {
        resources: images(&[kept; 3]),
        passes,
    })
}

fn compiled(graph: RenderGraphOfOneCompile) -> (RenderGraphOfOneCompile, CompiledRenderGraph) {
    let compiled = compile_the_render_graph(&graph).expect("the graph compiles");
    check_against_the_reference(&graph, &compiled).expect("the reference finds it sound");
    (graph, compiled)
}

/// The passes each rendering scope of `compiled` holds, by their places in
/// the graph.
fn passes_of_each_scope(compiled: &CompiledRenderGraph) -> Vec<Vec<usize>> {
    compiled
        .rendering_scopes
        .iter()
        .map(|scope| compiled.order[scope.passes.clone()].to_vec())
        .collect()
}

fn stores_of_each_scope(compiled: &CompiledRenderGraph) -> Vec<Vec<AttachmentStore>> {
    compiled
        .rendering_scopes
        .iter()
        .map(|scope| scope.stores.clone())
        .collect()
}

/// `pass`, its target declared not kept.
fn discarding(mut pass: PassOfTheGraph) -> PassOfTheGraph {
    for access in &mut pass.accesses {
        if let GraphAccessKind::ColorTarget { store, .. } = &mut access.kind {
            *store = TargetStore::Discard;
        }
    }
    pass
}

/// `pass`, drawing into the image at `target` too, as it does into its own.
fn also_into(mut pass: PassOfTheGraph, target: usize) -> PassOfTheGraph {
    let drawn = pass
        .accesses
        .iter()
        .find(|access| matches!(access.kind, GraphAccessKind::ColorTarget { .. }))
        .expect("the pass draws into a target");
    let also_drawn = super::super::GraphAccess {
        resource: target,
        ..drawn.clone()
    };
    pass.accesses.push(also_drawn);
    pass
}

#[test]
fn draws_over_one_target_share_a_scope_behind_one_barrier() {
    let (graph, compiled) = compiled_over_three_images(vec![
        draw("clear and draw", &[], 0, TargetLoad::Clear),
        draw("draw over", &[], 0, TargetLoad::Keep),
        draw("draw over again", &[], 0, TargetLoad::Keep),
    ]);
    assert_eq!(passes_of_each_scope(&compiled), [[0, 1, 2]]);
    assert_eq!(
        golden_lines_of(&graph),
        [
            "before clear and draw: image 1 levels 0..1 layers 0..1 UNDEFINED -> COLOR: NONE:NONE -> COLOR_ATTACHMENT_OUTPUT:COLOR_WRITE"
        ]
    );
}

/// Draws shading their tiles at the rates one image holds share a scope, which
/// has one image of rates; a draw that shades every pixel, or reads its rates
/// from another image, opens the next.
#[test]
fn a_draw_at_other_shading_rates_opens_a_scope_of_its_own() {
    let at_the_rates_of = |rates: Option<usize>, load| {
        let mut pass = draw("draw", &[], 0, load);
        pass.accesses.extend(
            rates.map(|image| access(image, GraphAccessKind::ShadingRates, VulkanStage::NONE)),
        );
        pass
    };
    let held = (imported_and_sampled(), AfterTheGraph::KeptAsLeft);
    let never = (SubresourceState::never_written(), AfterTheGraph::KeptAsLeft);
    let (graph, compiled) = compiled(RenderGraphOfOneCompile {
        resources: images(&[never, held, held]),
        passes: vec![
            at_the_rates_of(Some(1), TargetLoad::Clear),
            at_the_rates_of(Some(1), TargetLoad::Keep),
            at_the_rates_of(Some(2), TargetLoad::Keep),
            at_the_rates_of(None, TargetLoad::Keep),
        ],
    });
    assert_eq!(
        passes_of_each_scope(&compiled),
        [vec![0, 1], vec![2], vec![3]]
    );
    let first_barriers = golden_lines_of(&graph);
    assert!(
        first_barriers
            .iter()
            .any(|line| line.contains("image 2") && line.contains("-> GENERAL")),
        "the rates are read in the layout a dispatch writes them in: {first_barriers:?}"
    );
}

/// A color draw over the first image and the depth at 1, of `depth`'s kind.
fn draw_with_depth(name: &str, color: TargetLoad, depth: GraphAccessKind) -> PassOfTheGraph {
    let mut pass = draw(name, &[], 0, color);
    pass.accesses.push(access(1, depth, VulkanStage::NONE));
    pass
}

/// A draw that only tests depth joins the scope of one that writes it, whose
/// store keeps it. In a scope of its own it stores nothing, and a draw that
/// writes depth opens the next scope behind a barrier.
///
/// Fail-without-fix: let the writing draw join, and it writes behind a
/// barrier that waited on no write; store the depth of the scope that only
/// tests it, and that is a write nothing is ordered after.
#[test]
fn a_draw_that_only_tests_depth_shares_a_scope_but_opens_none_for_a_draw_that_writes_it() {
    let writes = |load| super::depth_target(load);
    let tests = GraphAccessKind::DepthTargetOnlyTested;
    let kept = (SubresourceState::never_written(), AfterTheGraph::KeptAsLeft);
    let over = |passes| {
        compiled(RenderGraphOfOneCompile {
            resources: vec![
                images(&[kept]).remove(0),
                super::super::GraphResource {
                    aspect: ImageAspect::Depth,
                    rests_in: VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
                    ..color_image(2, "depth", kept.0, kept.1)
                },
                color_image(3, "elsewhere", kept.0, kept.1),
            ],
            passes,
        })
        .1
    };

    let joined = over(vec![
        draw_with_depth("write", TargetLoad::Clear, writes(TargetLoad::Clear)),
        draw_with_depth("test", TargetLoad::Keep, tests),
        draw_with_depth("write again", TargetLoad::Keep, writes(TargetLoad::Keep)),
    ]);
    assert_eq!(passes_of_each_scope(&joined), [[0, 1, 2]]);
    assert_eq!(stores_of_each_scope(&joined), [[Stored, Stored]]);

    let opened_by_a_test = over(vec![
        draw_with_depth("write", TargetLoad::Clear, writes(TargetLoad::Clear)),
        draw("sample", &[0], 2, TargetLoad::Clear),
        draw_with_depth("test", TargetLoad::Keep, tests),
        draw_with_depth("test again", TargetLoad::Keep, tests),
        draw_with_depth("write again", TargetLoad::Keep, writes(TargetLoad::Keep)),
    ]);
    assert_eq!(
        passes_of_each_scope(&opened_by_a_test),
        [vec![0], vec![1], vec![2, 3], vec![4]]
    );
    assert_eq!(
        stores_of_each_scope(&opened_by_a_test),
        [
            vec![Stored, Stored],
            vec![Stored],
            vec![Stored, LeftAsItWas],
            vec![Stored, Stored]
        ]
    );
}

#[test]
fn a_draw_moves_up_past_what_it_shares_nothing_with_to_join_its_targets_scope() {
    let (_, compiled) = compiled_over_three_images(vec![
        draw("clear and draw", &[], 0, TargetLoad::Clear),
        draw("elsewhere", &[], 1, TargetLoad::Clear),
        dispatch("dispatch elsewhere", &[], 2),
        draw("draw over", &[], 0, TargetLoad::Keep),
    ]);
    assert_eq!(compiled.order, [0, 3, 1, 2]);
    assert_eq!(passes_of_each_scope(&compiled), [vec![0, 3], vec![1]]);
}

/// Fail-without-fix: drop any one of the conditions a draw joins a scope
/// under, and its case here shares one.
#[test]
fn a_draw_that_needs_a_scope_of_its_own_opens_one() {
    let over = |sampled: &[usize]| draw("draw over", sampled, 0, TargetLoad::Keep);
    let first = || draw("clear and draw", &[], 0, TargetLoad::Clear);
    let scopes_of = |passes| passes_of_each_scope(&compiled_over_three_images(passes).1);

    let samples_what_was_just_written = vec![first(), dispatch("write", &[], 1), over(&[1])];
    assert_eq!(scopes_of(samples_what_was_just_written), [[0], [2]]);

    let samples_what_needs_a_barrier = vec![dispatch("write", &[], 1), first(), over(&[1])];
    assert_eq!(scopes_of(samples_what_needs_a_barrier), [[1], [2]]);

    let its_target_is_read_between = vec![
        first(),
        draw("sample it", &[0], 1, TargetLoad::Clear),
        over(&[]),
    ];
    assert_eq!(scopes_of(its_target_is_read_between), [[0], [1], [2]]);

    let mut clears_one_target = also_into(over(&[]), 1);
    clears_one_target.accesses[0].kind = color_target(TargetLoad::Clear);
    let it_clears = vec![also_into(first(), 1), clears_one_target];
    assert_eq!(scopes_of(it_clears), [[0], [1]]);

    let mut over_fewer_pixels = over(&[]);
    over_fewer_pixels.kind = GraphPassKind::Raster { extent: (8, 8) };
    assert_eq!(scopes_of(vec![first(), over_fewer_pixels]), [[0], [1]]);

    let mut into_another_slice = over(&[]);
    into_another_slice.accesses[0].volume_slice = Some(1);
    assert_eq!(scopes_of(vec![first(), into_another_slice]), [[0], [1]]);

    let draws_nothing = |name| super::pass(name, RASTER, Vec::new());
    assert_eq!(
        scopes_of(vec![draws_nothing("one"), draws_nothing("other")]),
        [[0], [1]]
    );
}

#[test]
fn a_target_whose_contents_do_not_matter_is_neither_loaded_nor_cleared() {
    let (_, compiled) =
        compiled_over_three_images(vec![draw("draw", &[], 0, TargetLoad::DontCare)]);
    assert_eq!(compiled.attachment_starts, [[AttachmentStart::NotCaredFor]]);
}

/// Fail-without-fix: store by what each pass declared alone, and the target a
/// later pass samples is lost; store everything, and the unread one is kept.
#[test]
fn a_target_is_stored_where_something_reads_it_after() {
    let never = SubresourceState::never_written();
    let transient = (never, AfterTheGraph::HeldForThePassesAlone);
    let (_, compiled) = compiled(RenderGraphOfOneCompile {
        resources: images(&[
            transient,
            transient,
            (never, AfterTheGraph::LeftForLaterReaders),
            (never, AfterTheGraph::KeptAsLeft),
        ]),
        passes: vec![
            discarding(draw("sampled later", &[], 0, TargetLoad::Clear)),
            also_into(discarding(draw("an export", &[0], 2, TargetLoad::Clear)), 1),
            discarding(draw("declared not kept", &[0], 3, TargetLoad::Clear)),
        ],
    });
    assert_eq!(
        stores_of_each_scope(&compiled),
        [vec![Stored], vec![Stored, NotStored], vec![NotStored]]
    );
}

/// What a scope stores is what is read after its last draw, not its first.
#[test]
fn a_scope_stores_what_is_read_after_its_last_draw() {
    let transient = (
        SubresourceState::never_written(),
        AfterTheGraph::HeldForThePassesAlone,
    );
    let kept = (SubresourceState::never_written(), AfterTheGraph::KeptAsLeft);
    let (_, compiled) = compiled(RenderGraphOfOneCompile {
        resources: images(&[transient, kept]),
        passes: vec![
            also_into(draw("clear and draw", &[], 0, TargetLoad::Clear), 1),
            also_into(draw("draw over", &[], 0, TargetLoad::Keep), 1),
        ],
    });
    assert_eq!(stores_of_each_scope(&compiled), [[NotStored, Stored]]);
}

/// A resource held for the graph's passes alone may be one an earlier graph
/// drew into, whose pixels are none of this graph's.
///
/// Fail-without-fix: read whether it holds pixels from the state it enters
/// in, and the kept target loads them and the copy runs.
#[test]
fn what_an_earlier_graph_left_in_a_transient_is_not_read() {
    let resources = images(&[
        (imported_and_sampled(), AfterTheGraph::HeldForThePassesAlone),
        (imported_and_sampled(), AfterTheGraph::KeptAsLeft),
    ]);
    let (_, compiled) = compiled(RenderGraphOfOneCompile {
        resources: resources.clone(),
        passes: vec![
            draw("draw over", &[], 0, TargetLoad::Keep),
            draw("sample it", &[0], 1, TargetLoad::Clear),
        ],
    });
    assert_eq!(
        compiled.attachment_starts,
        [
            [AttachmentStart::ClearedAsNeverWritten],
            [AttachmentStart::ClearedToItsValue]
        ]
    );
    compile_the_render_graph(&RenderGraphOfOneCompile {
        resources,
        passes: vec![copy("copy it", 0, 1)],
    })
    .expect_err("no pass wrote the source");
}
