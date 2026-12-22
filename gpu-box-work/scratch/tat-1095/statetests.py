# statetests.py: adds the tests of an entry state moved with its layout kept, to ../tat-1095-a
import os
G=os.path.expanduser('~/worktrees/tat-1095-a/runtime/streamlib-engine/src/core/context/gpu_context/')
def E(p,*prs):
    s=open(G+p).read()
    for a,b in prs:
        assert s.count(a)==1,(p,s.count(a),a); s=s.replace(a,b)
    open(G+p,'w').write(s)
E('pass_recording.rs',('use super::*;\n\nuse super::pass_lowering','#[cfg(all(test, target_os = "linux"))]\nmod an_image_moved_since_it_was_planned_for_tests;\n\nuse super::*;\n\nuse super::pass_lowering'))
os.makedirs(G+'pass_recording',exist_ok=True)
open(G+'pass_recording/an_image_moved_since_it_was_planned_for_tests.rs','w').write('''// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A planned list submitted once other work moved the state of its image and
//! kept its layout.

use super::super::one_pass_over_a_surface_test_fixture::OnePassOverASurface;
use super::super::render_graph_compile::SubresourceState;
use super::*;
use crate::core::context::TextureAccessLeft;
use crate::core::rhi::{TextureDescriptor, TextureUsages, VulkanLayout};
use crate::vulkan::rhi::{StagesAndAccesses, VulkanAccess, VulkanStage};

const SURFACE_ID: &str = "cleared-in-the-layout-it-is-already-in";

fn planned(passes: &[LoweredPassNamed]) -> RecordedPassList {
    let graph = RenderGraphOfAPassList::of_the_lowered_passes(passes, &HashMap::new())
        .expect("the list has a graph");
    let compiled = compile_the_render_graph(&graph.graph).expect("the graph compiles");
    RecordedPassList { graph, compiled }
}

/// Every part of the state is compared, not the layout alone: a clear planned
/// from one state, and submitted from another in the same layout, waits for
/// what the image was left with since.
///
/// Fail-without-fix: leave any one part of the state out of the comparison,
/// and the clear keeps a barrier that does not wait for it.
#[test]
fn a_clear_waits_for_what_moved_its_image_and_kept_the_layout_since_it_was_planned() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a clear of an image moved since it was planned: no GPU — skipping");
        return;
    };
    let texture = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(4, 4, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::COPY_DST),
        )
        .expect("a texture to clear");
    gpu.register_texture_left_as(SURFACE_ID, texture, TextureAccessLeft::never_written());
    let clear = OnePassOverASurface::clearing(&gpu, SURFACE_ID, [0.0; 4]);

    let layout = VulkanLayout::TRANSFER_DST_OPTIMAL;
    let wrote = |stage| StagesAndAccesses::of(stage, VulkanAccess::TRANSFER_WRITE);
    let copied = SubresourceState::written_in(layout, wrote(VulkanStage::COPY));
    let cleared = SubresourceState::written_in(layout, wrote(VulkanStage::ALL_TRANSFER));
    let cleared_and_seen_by_the_clear = SubresourceState {
        visible_to: wrote(VulkanStage::ALL_TRANSFER),
        ..cleared
    };
    let read = StagesAndAccesses::of(VulkanStage::FRAGMENT_SHADER, VulkanAccess::NONE);
    for (what_moved, planned_from, submitted_from, waits_for) in [
        (
            "nothing the GPU waits for, then a write",
            SubresourceState {
                last_write: SubresourceState::never_written().last_write,
                ..cleared
            },
            cleared,
            wrote(VulkanStage::ALL_TRANSFER),
        ),
        (
            "a write in one stage, then in another",
            copied,
            cleared,
            wrote(VulkanStage::ALL_TRANSFER),
        ),
        (
            "a write already available, then one that is not",
            SubresourceState::written_in(
                layout,
                StagesAndAccesses::of(VulkanStage::ALL_TRANSFER, VulkanAccess::NONE),
            ),
            cleared,
            wrote(VulkanStage::ALL_TRANSFER),
        ),
        (
            "a write visible to the clear, then one visible to nothing",
            cleared_and_seen_by_the_clear,
            cleared,
            wrote(VulkanStage::ALL_TRANSFER),
        ),
        (
            "a write nothing read, then one a draw did",
            cleared_and_seen_by_the_clear,
            SubresourceState {
                reads: read,
                ..cleared_and_seen_by_the_clear
            },
            read,
        ),
    ] {
        let leave_the_image_in = |state: SubresourceState| {
            gpu.note_the_access_left_on_a_registered_texture(SURFACE_ID, state.into());
        };
        leave_the_image_in(planned_from);
        let mut list = planned(clear.lowered());
        leave_the_image_in(submitted_from);
        if !list.still_holds_after(&HashMap::new()) {
            list = planned(clear.lowered());
        }
        let [barrier] = &list.compiled.barriers_before[0].images[..] else {
            panic!("{what_moved}: the clear is behind no barrier of its image");
        };
        assert!(
            barrier.src.covers(waits_for),
            "{what_moved}: the clear waits for {:?}, not {waits_for:?}",
            barrier.src
        );
    }
}
''')
E('one_pass_over_a_surface_test_fixture.rs',
('''    /// Submit the list, answered before the GPU has run it.
''','''    pub(crate) fn lowered(&self) -> &[LoweredPassNamed] {
        &self.lowered
    }

    /// Submit the list together with `later`, each recorded before either is
    /// submitted, and finish both.
    pub(crate) fn run_together_with(self, later: Self) {
        let prepared = [self.lowered, later.lowered]
            .into_iter()
            .map(|passes| {
                self.gpu
                    .prepare_the_lowered_passes_to_submit_with_others(passes)
            })
            .collect();
        for list in self.gpu.submit_the_pass_lists_prepared_together(prepared) {
            self.gpu
                .wait_for_the_pass_list(list.in_flight.expect("the list is submitted"))
                .expect("the list completes");
        }
        expect_no_validation_error_since(&self.gpu, self.validation_errors_before);
    }

    /// Submit the list, answered before the GPU has run it.
'''),
('''        assert_eq!(
            validation_errors_so_far(&self.gpu),
            self.validation_errors_before,
            "the validation layer found an error in the list or in the work around it"
        );
''','''        expect_no_validation_error_since(&self.gpu, self.validation_errors_before);
'''),
('''/// How many errors the validation layer reported, where one is on.
''','''fn expect_no_validation_error_since(gpu: &GpuContext, errors_before: Option<usize>) {
    assert_eq!(
        validation_errors_so_far(gpu),
        errors_before,
        "the validation layer found an error in the list or in the work around it"
    );
}

/// How many errors the validation layer reported, where one is on.
'''))
E('a_pass_list_waits_for_the_list_before_it_tests.rs',('''/// A storage buffer of [`SIDE`] values, whose''','''/// Two lists recorded before either is submitted clear one image in the layout
/// it is already in, so the first moves no layout and leaves a write behind:
/// the second is recorded again, waiting for that write.
///
/// Fail-without-fix: compare only the layout an image is found in, and
/// synchronization validation finds the second clear racing the first.
#[test]
fn a_list_waits_for_a_write_in_the_same_layout_by_the_list_recorded_with_it() {
    const CLEARED_SURFACE_ID: &str = "what-two-lists-clear-in-one-layout";
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("two lists clearing one image in one layout: no GPU — skipping");
        return;
    };
    let cleared = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
        )
        .expect("a texture whose memory cannot leave the process");
    gpu.register_texture_left_as(
        CLEARED_SURFACE_ID,
        cleared,
        TextureAccessLeft::never_written(),
    );
    let clearing_to =
        |color| OnePassOverASurface::clearing(&gpu, CLEARED_SURFACE_ID, color);
    let ahead_of_both = clearing_to([0.0; 4]);
    ahead_of_both.finish(ahead_of_both.submit());
    // As a submission outside any list leaves it behind its own barrier.
    gpu.note_the_access_left_on_a_registered_texture(
        CLEARED_SURFACE_ID,
        TextureAccessLeft::visible_to_every_later_command(VulkanLayout::TRANSFER_DST_OPTIMAL),
    );
    let recorded_again_before = gpu.pass_lists_recorded_again();
    clearing_to([1.0, 0.0, 0.0, 1.0]).run_together_with(clearing_to([0.0, 1.0, 0.0, 1.0]));
    assert_eq!(gpu.pass_lists_recorded_again() - recorded_again_before, 1);
    let sampling = OnePassOverASurface::sampling(&gpu, CLEARED_SURFACE_ID);
    sampling.finish(sampling.submit());
    assert_eq!(
        sampling.sampled_texels(),
        [0, 255, 0, 255].repeat((SIDE * SIDE) as usize)
    );
}

/// A storage buffer of [`SIDE`] values, whose'''))
