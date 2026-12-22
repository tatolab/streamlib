// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which passes a compiled graph leaves out: only those whose every write
//! nothing reads.

use streamlib_consumer_rhi::VulkanLayout;

use super::super::{
    AfterTheGraph, GraphAccessKind, GraphPassKind, PassOfTheGraph, RenderGraphOfOneCompile,
    SubresourceState, TargetLoad, compile_the_render_graph,
};
use super::reference_checker::check_against_the_reference;
use super::{access, buffer, color_image, copy, dispatch, draw, pass};
use crate::vulkan::rhi::{StagesAndAccesses, VulkanAccess, VulkanStage};

/// The passes of `passes` that run, over two transients, an image kept as it
/// is left, and a buffer kept as it is left.
fn passes_that_run(passes: Vec<PassOfTheGraph>) -> Vec<usize> {
    let never = SubresourceState::never_written();
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            color_image(1, "transient", never, AfterTheGraph::HeldForThePassesAlone),
            color_image(2, "other", never, AfterTheGraph::HeldForThePassesAlone),
            color_image(3, "kept", never, AfterTheGraph::KeptAsLeft),
            buffer(4, "values", never, AfterTheGraph::KeptAsLeft),
        ],
        passes,
    };
    let compiled = compile_the_render_graph(&graph).expect("the graph compiles");
    check_against_the_reference(&graph, &compiled).expect("the reference finds it sound");
    compiled.order
}

/// Fail-without-fix: run every pass, or cull only the last of a chain nothing
/// reads the end of.
#[test]
fn a_chain_of_passes_nothing_reads_the_end_of_is_culled_whole() {
    assert_eq!(
        passes_that_run(vec![
            draw("start the chain", &[], 0, TargetLoad::Clear),
            draw("end the chain", &[0], 1, TargetLoad::Clear),
            draw("draw the picture", &[], 2, TargetLoad::Clear),
        ]),
        [2]
    );
}

/// Fail-without-fix: cull a pass by its first write alone, and the one that
/// also writes a buffer is lost.
#[test]
fn a_pass_that_writes_anything_read_after_it_runs() {
    let mut writes_a_buffer_too = dispatch("write both", &[], 0);
    writes_a_buffer_too.accesses.push(access(
        3,
        GraphAccessKind::StorageBuffer {
            reads: false,
            writes: true,
        },
        VulkanStage::COMPUTE_SHADER,
    ));
    let writes_nothing = pass("write nothing", GraphPassKind::Compute, Vec::new());
    assert_eq!(
        passes_that_run(vec![
            writes_a_buffer_too,
            writes_nothing,
            draw("draw what is sampled", &[], 1, TargetLoad::Clear),
            draw("sample it", &[1], 2, TargetLoad::Clear),
        ]),
        [0, 1, 2, 3]
    );
}

/// An export only a culled pass reads is left for its readers all the same.
///
/// Fail-without-fix: close only over what the passes that ran named, and the
/// export stays in the layout it was drawn in.
#[test]
fn an_export_only_a_culled_pass_reads_is_still_left_for_its_readers() {
    let drawn = SubresourceState::written_in(
        VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        StagesAndAccesses::of(
            VulkanStage::COLOR_ATTACHMENT_OUTPUT,
            VulkanAccess::COLOR_ATTACHMENT_WRITE,
        ),
    );
    let never = SubresourceState::never_written();
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            color_image(1, "export", drawn, AfterTheGraph::LeftForLaterReaders),
            color_image(2, "transient", never, AfterTheGraph::HeldForThePassesAlone),
        ],
        passes: vec![draw("sample it", &[0], 1, TargetLoad::Clear)],
    };
    let compiled = compile_the_render_graph(&graph).expect("the graph compiles");
    check_against_the_reference(&graph, &compiled).expect("the reference finds it sound");
    assert!(compiled.order.is_empty());
    assert_eq!(
        compiled.states_left[0].layout,
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL
    );
}

/// A source nothing has written is still that once the copy out of it is left
/// out, whatever later work finds it: taken for written, a later copy of it
/// would run.
///
/// Fail-without-fix: close the graph over every resource a pass names, and the
/// source is moved to `GENERAL` and left there as though written.
#[test]
fn a_never_written_source_of_a_culled_copy_is_left_never_written() {
    let never = SubresourceState::never_written();
    for after_the_graph in [
        AfterTheGraph::KeptAsLeft,
        AfterTheGraph::LeftForLaterReaders,
        AfterTheGraph::LeftInTheLayoutItEnteredIn,
    ] {
        let graph = RenderGraphOfOneCompile {
            resources: vec![
                color_image(1, "source", never, after_the_graph),
                color_image(2, "transient", never, AfterTheGraph::HeldForThePassesAlone),
            ],
            passes: vec![copy("copy it", 0, 1)],
        };
        let compiled = compile_the_render_graph(&graph).expect("the graph compiles");
        check_against_the_reference(&graph, &compiled).expect("the reference finds it sound");
        assert!(compiled.order.is_empty());
        assert_eq!(compiled.states_left[0], never, "{after_the_graph:?}");
        assert!(compiled.closing_barriers.images.is_empty());
    }
}

/// Fail-without-fix: count every later read as one of this write, and the
/// draw the next one clears over runs.
#[test]
fn a_draw_cleared_over_before_anything_reads_it_is_culled() {
    let clear = |name| draw(name, &[], 0, TargetLoad::Clear);
    let sample = |name| draw(name, &[0], 2, TargetLoad::Clear);
    assert_eq!(
        passes_that_run(vec![clear("lost"), clear("sampled"), sample("sample it")]),
        [1, 2]
    );
}

/// Fail-without-fix: cull by what reads each write alone, and a draw into an
/// image that outlives the graph is lost where a later one clears over it.
#[test]
fn a_draw_into_a_kept_image_runs_though_the_next_clears_over_it() {
    let clear = |name| draw(name, &[], 2, TargetLoad::Clear);
    assert_eq!(passes_that_run(vec![clear("one"), clear("other")]), [0, 1]);
}
