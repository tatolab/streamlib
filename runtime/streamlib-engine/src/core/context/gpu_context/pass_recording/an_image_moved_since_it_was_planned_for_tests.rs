// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A planned list submitted once other work moved the state of its image and
//! kept its layout.

use super::super::one_pass_over_a_surface_test_fixture::OnePassOverASurface;
use super::super::render_graph_compile::{RenderGraphCompilesKept, SubresourceState};
use super::*;
use crate::core::context::TextureAccessLeft;
use crate::core::rhi::{TextureDescriptor, TextureUsages, VulkanLayout};
use crate::vulkan::rhi::{StagesAndAccesses, VulkanAccess, VulkanStage};

const SURFACE_ID: &str = "cleared-in-the-layout-it-is-already-in";

/// Every part of the state is compared, not the layout alone: a clear planned
/// from one state, and submitted from another in the same layout, waits for
/// what the image was left with since, though its compile is kept.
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
        for compiles_kept in [None, Some(RenderGraphCompilesKept::default())] {
            leave_the_image_in(planned_from);
            let mut list = gpu
                .plan_the_passes(clear.lowered(), compiles_kept.as_ref())
                .expect("the list is planned");
            leave_the_image_in(submitted_from);
            gpu.bring_the_plan_up_to_date(
                &mut list,
                clear.lowered(),
                compiles_kept.as_ref(),
                &HashMap::new(),
            )
            .expect("the list is planned again");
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
}
