// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which graphs a program's kept compiles serve: those that compile alike,
//! and no other.

use std::sync::Arc;

use streamlib_consumer_rhi::VulkanLayout;

use super::super::{
    AfterTheGraph, AttachmentStart, GraphResource, GraphResourceKey, RenderGraphCompilesKept,
    RenderGraphOfOneCompile, SubresourceState, SubresourcesWritten, TargetLoad,
    compile_the_render_graph,
};
use super::{color_image, draw};
use crate::vulkan::rhi::{ImageAspect, StagesAndAccesses, VulkanAccess, VulkanStage};

/// A draw sampling an image it finds as `entry` into one nothing wrote.
fn sampling_what_enters_as(entry: SubresourceState) -> RenderGraphOfOneCompile {
    RenderGraphOfOneCompile {
        resources: vec![
            color_image(1, "sampled", entry, AfterTheGraph::KeptAsLeft),
            color_image(
                2,
                "drawn",
                SubresourceState::never_written(),
                AfterTheGraph::LeftForLaterReaders,
            ),
        ],
        passes: vec![draw("sample it", &[0], 1, TargetLoad::Clear)],
    }
}

fn drawn_into() -> SubresourceState {
    SubresourceState::written_in(
        VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        StagesAndAccesses::of(
            VulkanStage::COLOR_ATTACHMENT_OUTPUT,
            VulkanAccess::COLOR_ATTACHMENT_WRITE,
        ),
    )
}

/// Fail-without-fix: compare the handles too, or what the tests call each
/// pass, and a pool's next frame compiles again.
#[test]
fn a_graph_alike_in_all_but_its_images_takes_the_kept_compile() {
    let kept = RenderGraphCompilesKept::default();
    let first = sampling_what_enters_as(drawn_into());
    let mut next = first.clone();
    next.resources[0].key = GraphResourceKey::Image(11);
    next.resources[1].key = GraphResourceKey::Image(12);
    next.passes[0].name = "sample the next frame".to_owned();

    let compiled = kept.compile_of(&first).expect("the graph compiles");
    let again = kept.compile_of(&next).expect("the graph compiles");
    assert!(!compiled.was_kept && again.was_kept);
    assert!(Arc::ptr_eq(&compiled.compiled, &again.compiled));
}

/// A kept compile holds only from the states it was compiled from: every
/// other entry compiles anew, to what a compile of that graph alone comes to.
///
/// Fail-without-fix: leave the entry out of what two graphs are compared by,
/// and the image drawn into is sampled behind the barriers of one already
/// readable.
#[test]
fn a_kept_compile_never_serves_a_graph_entering_in_another_state() {
    let readable =
        SubresourceState::visible_to_every_later_command(VulkanLayout::SHADER_READ_ONLY_OPTIMAL);
    let read_since = SubresourceState {
        reads: StagesAndAccesses::of(
            VulkanStage::COMPUTE_SHADER,
            VulkanAccess::SHADER_SAMPLED_READ,
        ),
        ..readable
    };
    let kept = RenderGraphCompilesKept::default();
    for entry in [
        readable,
        read_since,
        drawn_into(),
        SubresourceState::never_written(),
    ] {
        let graph = sampling_what_enters_as(entry);
        let found = kept.compile_of(&graph).expect("the graph compiles");
        let compiled = compile_the_render_graph(&graph).expect("the graph compiles");
        assert!(
            !found.was_kept,
            "{entry:?} was entered in by no graph before"
        );
        assert!(
            found.compiled.records_what(&compiled),
            "entering as {entry:?}"
        );
        assert_eq!(found.compiled.states_left, compiled.states_left);
    }
}

/// Two graphs entering in one state are told apart by which levels anything
/// wrote: a draw keeping the second level loads it in one and clears it in
/// the other.
///
/// Fail-without-fix: leave the levels written out of what two graphs are
/// compared by, and the second graph loads a level nothing wrote.
#[test]
fn a_kept_compile_never_serves_a_graph_whose_levels_were_not_written_alike() {
    let keeping_the_second_level = |written_before| {
        let mut kept_level = draw("draw over it", &[], 0, TargetLoad::Keep);
        kept_level.accesses[0].levels = 1..2;
        RenderGraphOfOneCompile {
            resources: vec![GraphResource {
                mip_levels: 2,
                written_before,
                ..color_image(1, "chain", drawn_into(), AfterTheGraph::KeptAsLeft)
            }],
            passes: vec![kept_level],
        }
    };
    let kept = RenderGraphCompilesKept::default();
    for (written_before, start) in [
        (
            SubresourcesWritten::AsTheirStateSays,
            AttachmentStart::Loaded,
        ),
        (
            SubresourcesWritten::Each([true, false].into()),
            AttachmentStart::ClearedAsNeverWritten,
        ),
    ] {
        let found = kept
            .compile_of(&keeping_the_second_level(written_before))
            .expect("the graph compiles");
        assert!(!found.was_kept);
        assert_eq!(found.compiled.attachment_starts[0], [start]);
    }
}

/// A surface may be given a texture of another shape between two ticks, and a
/// pass may name another part of it.
///
/// Fail-without-fix: leave any one of these out of what two graphs are
/// compared by, and the graph takes barriers planned over other subresources
/// or into another layout.
#[test]
fn a_kept_compile_never_serves_a_graph_over_another_shape_or_another_part_of_it() {
    let first = sampling_what_enters_as(drawn_into());
    let changes: [(&str, fn(&mut RenderGraphOfOneCompile)); 9] = [
        ("more levels", |graph| graph.resources[0].mip_levels += 1),
        ("more layers", |graph| graph.resources[0].array_layers += 1),
        ("another aspect", |graph| {
            graph.resources[0].aspect = ImageAspect::Depth;
        }),
        ("another layout to rest in", |graph| {
            graph.resources[0].rests_in = VulkanLayout::GENERAL;
        }),
        ("another end", |graph| {
            graph.resources[0].after_the_graph = AfterTheGraph::LeftForLaterReaders;
        }),
        ("another resource", |graph| {
            graph.resources.push(graph.resources[0].clone());
        }),
        ("another level named", |graph| {
            graph.passes[0].accesses[0].levels = 1..2;
        }),
        ("another layer named", |graph| {
            graph.passes[0].accesses[0].layers = 1..2;
        }),
        ("another stage", |graph| {
            graph.passes[0].accesses[0].shader_stages = VulkanStage::VERTEX_SHADER;
        }),
    ];
    for (what_changed, change) in changes {
        let mut changed = first.clone();
        change(&mut changed);
        assert!(
            !changed.compiles_as(&first) && !first.compiles_as(&changed),
            "{what_changed}: the graphs compile alike"
        );
    }
}

/// Fail-without-fix: keep every compile, or let go of one just used.
#[test]
fn only_the_compiles_used_longest_ago_are_let_go_of() {
    let kept = RenderGraphCompilesKept::default();
    let drawn_at = |levels: u32| {
        let mut graph = sampling_what_enters_as(drawn_into());
        graph.resources[0].mip_levels = levels;
        graph
    };
    let was_kept = |levels: u32| {
        kept.compile_of(&drawn_at(levels))
            .expect("the graph compiles")
            .was_kept
    };
    for levels in 1..=super::super::compiles_kept::MOST_COMPILES_KEPT as u32 {
        assert!(!was_kept(levels));
    }
    assert!(was_kept(1), "the first is kept, and is now the latest used");
    assert!(!was_kept(100), "one more than the most kept");
    assert!(was_kept(1), "the latest used stays");
    assert!(!was_kept(2), "the one used longest ago was let go of");
}
