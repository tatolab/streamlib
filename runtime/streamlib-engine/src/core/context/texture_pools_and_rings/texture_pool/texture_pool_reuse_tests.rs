// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::context::GpuContext;
use crate::core::context::TextureAccessLeft;

fn gpu_context_or_skip() -> Option<GpuContext> {
    match GpuContext::init_for_platform_sync() {
        Ok(gpu) => Some(gpu),
        Err(no_device) => {
            tracing::warn!("no GPU device, so the texture pool reuse test skips: {no_device}");
            None
        }
    }
}

fn a_16_square_rgba8_texture() -> TexturePoolDescriptor {
    TexturePoolDescriptor::new(16, 16, TextureFormat::Rgba8Unorm)
        .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST)
}

#[test]
fn a_texture_pool_slot_a_reader_still_holds_is_not_handed_to_another_acquire() {
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    let pool = gpu.texture_pool();
    let shape = a_16_square_rgba8_texture();
    let handle = pool.acquire(&shape, None).expect("a texture");
    let held_slot_id = handle.slot_id();
    let reader = handle.texture_clone();
    drop(handle);

    let next = pool.acquire(&shape, None).expect("a texture");
    assert_ne!(
        next.slot_id(),
        held_slot_id,
        "a slot was handed out again while a reader still held its texture"
    );
    drop(next);
    drop(reader);

    let once_let_go = pool.acquire(&shape, None).expect("a texture");
    let other = pool.acquire(&shape, None).expect("a texture");
    assert!(
        [once_let_go.slot_id(), other.slot_id()].contains(&held_slot_id),
        "the slot was never handed out again once its reader let go"
    );
    assert_eq!(pool.slot_count_of_the_shape_of(&shape), 2);
}

/// The race of a resolve against a release, at the point where the resolve has
/// cloned the registration and the release has unregistered the texture and
/// let its handle go: the next acquire must not write into the texture the
/// resolver is drawing from.
#[test]
fn a_texture_resolved_as_its_slot_is_released_is_never_handed_to_another_acquire() {
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    let shape = a_16_square_rgba8_texture();
    let handle = gpu.acquire_texture(&shape).expect("a texture");
    let released_slot_id = handle.slot_id();
    let surface_id = uuid::Uuid::new_v4().to_string();
    gpu.register_texture_left_as(
        &surface_id,
        handle.texture_clone(),
        TextureAccessLeft::never_written(),
    );

    let resolved = gpu
        .resolve_texture_registration_by_surface_id(&surface_id, None, 16, 16)
        .expect("the registered texture resolves");
    gpu.unregister_texture(&surface_id);
    drop(handle);

    let next = gpu.acquire_texture(&shape).expect("a texture");
    assert_ne!(
        next.slot_id(),
        released_slot_id,
        "a texture a resolver still held was handed to another acquire"
    );
    drop(resolved);
}

/// A released flat chain and a cube of the same extent, format, usage and
/// level count are different textures: the cube acquire gets a slot of its
/// own shape, never the flat one back.
#[test]
fn a_cube_acquire_is_never_handed_a_released_flat_slot_of_the_same_extent() {
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    let pool = gpu.texture_pool();
    let flat = TexturePoolDescriptor::new(16, 16, TextureFormat::Rgba8Unorm)
        .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING)
        .with_mip_level_count(5);
    let flat_handle = pool.acquire(&flat, None).expect("a flat chain");
    let flat_slot_id = flat_handle.slot_id();
    drop(flat_handle);

    let cube = flat.clone().with_shape(TextureShape::Cube);
    let cube_handle = pool.acquire(&cube, None).expect("a cube");
    assert_ne!(
        cube_handle.slot_id(),
        flat_slot_id,
        "a cube acquire was handed the released flat slot"
    );
    assert_eq!(cube_handle.texture().shape(), TextureShape::Cube);
    assert_eq!(pool.slot_count_of_the_shape_of(&flat), 1);
    assert_eq!(pool.slot_count_of_the_shape_of(&cube), 1);
}
