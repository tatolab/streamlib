// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pixel buffer copied into a registered texture, and the barrier ahead of
//! a trace transitioning a storage image it writes, each signal the
//! texture's completion timeline in their own submission, as a batch of
//! passes writing it does.

use std::sync::Arc;

use super::gpu_held_back_by_a_test_fixture::a_write_outside_a_pass_list_held_back_on_the_gpu;
use super::registered_texture_readback_test_fixture::bytes_of_a_registered_texture;
use super::surface_bound_kernel_binding::{
    ResolvedSurfaceBoundKernelBinding, transition_bound_kernel_inputs_into_descriptor_layouts,
};
use crate::core::context::{
    GpuContext, PooledTextureHandle, SurfaceBoundKernelBindingResource, TexturePoolDescriptor,
};
use crate::core::rhi::{PixelFormat, TextureFormat, TextureUsages, VulkanLayout};
use crate::vulkan::rhi::{HostVulkanTimelineSemaphore, VulkanStage};

const SIDE: u32 = 32;

/// A texture registered under `surface_id` whose writes signal a completion
/// timeline of its own.
fn a_texture_carrying_a_completion_timeline(
    gpu: &GpuContext,
    surface_id: &str,
    usage: TextureUsages,
) -> PooledTextureHandle {
    let texture = gpu
        .acquire_texture(
            &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(usage),
        )
        .expect("a texture");
    let completion_timeline = Arc::new(
        HostVulkanTimelineSemaphore::new(gpu.device().inner.device(), 0)
            .expect("a completion timeline"),
    );
    gpu.register_texture_with_completion_timeline(
        surface_id,
        texture.texture().clone(),
        Some(completion_timeline),
    );
    texture
}

/// A pixel buffer copied into a texture whose writes signal a completion
/// timeline, held back on the GPU: the copy records the value it signals on
/// the texture's timeline, which the timeline has not reached while the GPU is
/// held back, and reaches once it is let go; the texture holds the buffer's
/// bytes.
///
/// Fail-without-fix: submit the copy signaling nothing, and the texture
/// records no latest write, so a reader checking it out waits for nothing.
#[test]
fn a_pixel_buffer_copied_into_a_texture_signals_its_completion_timeline() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a_pixel_buffer_copied_into_a_texture: no GPU — skipping");
        return;
    };
    const SURFACE_ID: &str = "a-texture-a-pixel-buffer-is-copied-into";
    let texture = a_texture_carrying_a_completion_timeline(
        &gpu,
        SURFACE_ID,
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
    );
    let bytes: Vec<u8> = (0..SIDE * SIDE * 4).map(|at| (at % 251) as u8).collect();
    let (_pool_id, copied_from) = gpu
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
        .expect("a pixel buffer");
    copied_from
        .write_this_plane_from(0, &bytes)
        .expect("the pixel buffer is written");

    let (copied, _value_signaled) =
        a_write_outside_a_pass_list_held_back_on_the_gpu(&gpu, SURFACE_ID, || {
            gpu.copy_pixel_buffer_to_texture(
                &copied_from,
                texture.texture(),
                SURFACE_ID,
                SIDE,
                SIDE,
            )
        });
    copied.expect("the pixel buffer is copied");
    assert_eq!(
        bytes_of_a_registered_texture(&gpu, SURFACE_ID, 4),
        bytes,
        "the texture holds the pixel buffer's bytes"
    );
}

/// The barrier ahead of a trace, transitioning a storage image whose writes
/// signal a completion timeline, held back on the GPU: it records the value
/// it signals on the image's timeline, which the timeline has not reached
/// while the GPU is held back, and reaches once it is let go, and the image
/// rests in the layout a storage descriptor requires.
///
/// Fail-without-fix: submit the barrier signaling nothing, and the image
/// records no latest write, so a reader checking it out waits for nothing.
#[test]
fn the_barrier_ahead_of_a_run_signals_the_completion_timeline_of_a_storage_image_it_transitions() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("the_barrier_ahead_of_a_run: no GPU — skipping");
        return;
    };
    const SURFACE_ID: &str = "a-storage-image-a-run-is-about-to-write";
    let _texture = a_texture_carrying_a_completion_timeline(
        &gpu,
        SURFACE_ID,
        TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC,
    );
    let registration = gpu
        .producer_registered_texture_for_surface_id(SURFACE_ID)
        .expect("the storage image is registered");

    let (transitioned, _value_signaled) =
        a_write_outside_a_pass_list_held_back_on_the_gpu(&gpu, SURFACE_ID, || {
            let bound_inputs = [ResolvedSurfaceBoundKernelBinding {
                binding_slot: 0,
                element: 0,
                name: "output",
                target_id: SURFACE_ID,
                surface_bound_resource: SurfaceBoundKernelBindingResource::StorageImage(
                    registration.clone(),
                ),
            }];
            transition_bound_kernel_inputs_into_descriptor_layouts(
                &gpu,
                &mut None,
                "the_barrier_ahead_of_a_run_test",
                VulkanStage::ALL_COMMANDS,
                &bound_inputs,
            )
        });
    transitioned.expect("the storage image is transitioned");
    assert_eq!(
        registration.current_layout(),
        VulkanLayout::GENERAL,
        "the storage image rests in the layout a storage descriptor requires"
    );
}
