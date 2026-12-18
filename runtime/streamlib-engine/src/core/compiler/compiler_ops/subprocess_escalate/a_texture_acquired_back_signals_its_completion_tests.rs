// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A texture this process registered, acquired back from the external queue
//! family after a helper holding it checked out released it there, signals
//! its completion timeline in the acquire's own submission: the acquire
//! rewrites the image's layout, as any write of it does.

use std::sync::Arc;

use super::gpu_held_back_by_a_test_fixture::a_write_outside_a_pass_list_held_back_on_the_gpu;
use crate::core::context::{GpuContext, TexturePoolDescriptor};
use crate::core::rhi::{TextureFormat, TextureUsages, VulkanLayout};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;
const SURFACE_ID: &str = "a-texture-a-helper-released";

/// A texture whose writes signal a completion timeline, checked out by a
/// helper that released it in GENERAL, acquired back while the GPU is held
/// back: the acquire records the value it signals on the texture's timeline,
/// which the timeline has not reached while the GPU is held back, and reaches
/// once it is let go, and the texture's layout is the one the helper released
/// it in.
///
/// Fail-without-fix: submit the acquire signaling nothing, and the texture
/// records no latest write, so a reader checking it out waits for nothing.
#[test]
fn a_texture_acquired_back_from_a_helper_signals_its_completion_timeline() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a_texture_acquired_back_from_a_helper: no GPU — skipping");
        return;
    };
    let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let texture = gpu
        .acquire_texture(
            &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
            ),
        )
        .expect("a texture");
    let completion_timeline = Arc::new(
        HostVulkanTimelineSemaphore::new(gpu.device().inner.device(), 0)
            .expect("a completion timeline"),
    );
    gpu.register_texture_with_completion_timeline(
        SURFACE_ID,
        texture.texture().clone(),
        Some(completion_timeline),
    );
    let check_out_leases = service.check_out_leases();
    let helper = check_out_leases.mint_holder_id();
    check_out_leases
        .record_check_out_lease(SURFACE_ID, helper)
        .expect("the helper checks the texture out");
    assert!(
        check_out_leases
            .record_image_layout_a_check_out_holder_released_in(
                SURFACE_ID,
                helper,
                VulkanLayout::GENERAL.0,
            )
            .expect("the release is recorded"),
        "the helper holding a lease released the texture"
    );

    let (acquired, _value_signaled) =
        a_write_outside_a_pass_list_held_back_on_the_gpu(&gpu, SURFACE_ID, || {
            gpu.acquire_the_registered_texture_a_check_out_holder_released(SURFACE_ID)
        });
    acquired.expect("the texture is acquired back");
    assert_eq!(
        gpu.producer_registered_texture_for_surface_id(SURFACE_ID)
            .expect("the texture stays registered")
            .current_layout(),
        VulkanLayout::GENERAL,
        "the texture rests in the layout the helper released it in"
    );
    drop(texture);
    service.stop();
}
