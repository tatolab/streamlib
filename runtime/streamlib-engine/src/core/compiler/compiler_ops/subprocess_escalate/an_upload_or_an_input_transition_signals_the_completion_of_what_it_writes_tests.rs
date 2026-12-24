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
use crate::core::context::gpu_context::render_graph_compile::SubresourcesWritten;
use crate::core::context::{
    GpuContext, PooledTextureHandle, SurfaceBoundKernelBindingResource, TextureAccessLeft,
    TexturePoolDescriptor, TextureRegistration,
};
use crate::core::rhi::{
    PixelFormat, TextureDescriptor, TextureFormat, TextureUsages, VulkanLayout,
};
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

/// A float pixel buffer's id resolves to a float texture holding its bytes, light brighter than
/// white among them, whatever the slot's texture held before.
///
/// Fail-without-fix: make the texture 8-bit, and it holds half the buffer's rows, read as bytes.
#[test]
fn a_float_pixel_buffer_resolves_to_a_float_texture_holding_its_bytes() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a_float_pixel_buffer_resolves_to_a_float_texture: no GPU — skipping");
        return;
    };
    const FOUR_AND_A_HALF_AS_A_HALF_FLOAT: [u8; 2] = 0x4480_u16.to_le_bytes();
    let bytes = FOUR_AND_A_HALF_AS_A_HALF_FLOAT.repeat((SIDE * SIDE * 4) as usize);
    let (pool_id, pixel_buffer) = gpu
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba16Float)
        .expect("a pixel buffer");
    pixel_buffer
        .write_this_plane_from(0, &bytes)
        .expect("the pixel buffer is written");
    let resolved = gpu
        .resolve_texture_registration_by_surface_id(&pool_id.to_string(), None, SIDE, SIDE)
        .expect("the pixel buffer's id resolves to a texture");
    assert_eq!(resolved.texture().format(), TextureFormat::Rgba16Float);
    const SURFACE_ID: &str = "the-texture-a-float-pixel-buffer-resolved-to";
    gpu.register_texture_left_as(
        SURFACE_ID,
        resolved.texture().clone(),
        resolved.access_left(),
    );
    assert_eq!(bytes_of_a_registered_texture(&gpu, SURFACE_ID, 8), bytes);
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

/// A texture of two levels nothing wrote, registered under `surface_id`.
fn a_texture_of_two_levels_nothing_wrote(
    gpu: &GpuContext,
    surface_id: &str,
    usage: TextureUsages,
) -> TextureRegistration {
    let texture = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(usage)
                .with_mip_level_count(2),
        )
        .expect("a texture of two levels");
    gpu.register_texture_left_as(surface_id, texture, TextureAccessLeft::never_written());
    gpu.producer_registered_texture_for_surface_id(surface_id)
        .expect("the texture is registered")
}

/// The first level alone counts as written, so a read of the second is still
/// known to read nothing.
fn assert_the_first_level_alone_was_written(registration: &TextureRegistration) {
    let (_, written) = registration.state_left_and_subresources_written();
    assert_eq!(
        written,
        SubresourcesWritten::Each(Arc::from([true, false].as_slice()))
    );
}

/// Fail-without-fix: note the upload as a write of the texture whole, and the
/// level it left empty counts as written.
#[test]
fn a_pixel_buffer_copied_into_a_texture_of_two_levels_leaves_the_second_unwritten() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a_pixel_buffer_copied_into_two_levels: no GPU — skipping");
        return;
    };
    const SURFACE_ID: &str = "two-levels-a-pixel-buffer-is-copied-into";
    let registration = a_texture_of_two_levels_nothing_wrote(
        &gpu,
        SURFACE_ID,
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
    );
    let (_pool_id, copied_from) = gpu
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
        .expect("a pixel buffer");
    gpu.copy_pixel_buffer_to_texture(&copied_from, registration.texture(), SURFACE_ID, SIDE, SIDE)
        .expect("the pixel buffer is copied");
    assert_the_first_level_alone_was_written(&registration);
}

/// A trace writes a storage image through a view of its first level.
///
/// Fail-without-fix: note the run as a write of the texture whole, and the
/// level its descriptor never covered counts as written.
#[test]
fn a_run_binding_a_storage_image_of_two_levels_leaves_the_second_unwritten() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a_run_binding_two_levels: no GPU — skipping");
        return;
    };
    const SURFACE_ID: &str = "two-levels-a-run-is-about-to-write";
    let registration = a_texture_of_two_levels_nothing_wrote(
        &gpu,
        SURFACE_ID,
        TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC,
    );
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
        "a_run_binding_two_levels_test",
        VulkanStage::ALL_COMMANDS,
        &bound_inputs,
    )
    .expect("the storage image is transitioned");
    assert_the_first_level_alone_was_written(&registration);
}
