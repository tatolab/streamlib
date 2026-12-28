// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `convert_surface_into` over a Direct3D 11 texture another program draws into and shares, the way
//! a browser page's paint arrives. GPU-gated: each skips when no device is present, or when the
//! device shares no memory.

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
};

use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::tests::{
    PIXEL_HEIGHT, PIXEL_WIDTH, a_storage_texture, bt709_limited, convert_through_the_escalate_op,
    gpu_or_skip, read_registered_texture, storage_and_copy_usage,
};
use crate::core::context::GpuContext;
use crate::core::rhi::TextureFormat;
use crate::core::test_support::a_program_that_opens_shared_d3d11_textures::AProgramThatOpensSharedTextures;
use crate::core::test_support::{
    LiveSurfaceShareServiceForATest, skipped_for_want_of_memory_export,
};

/// RGBA texels, each unlike its neighbors, that differ in every texel from one `picture` to the
/// next.
fn rgba_of_picture(picture: u8) -> Vec<u8> {
    (0..PIXEL_HEIGHT)
        .flat_map(|row| {
            (0..PIXEL_WIDTH).flat_map(move |column| {
                [
                    (column * 7) as u8 ^ picture,
                    (row * 13) as u8,
                    ((column + row) * 3) as u8,
                    255,
                ]
            })
        })
        .collect()
}

/// `rgba` with the bytes of each texel in the order `format` stores them.
fn texels_as_stored(rgba: &[u8], format: DXGI_FORMAT) -> Vec<u8> {
    let mut texels = rgba.to_vec();
    if format == DXGI_FORMAT_B8G8R8A8_UNORM {
        for texel in texels.as_chunks_mut::<4>().0 {
            texel.swap(0, 2);
        }
    }
    texels
}

fn gpu_that_shares_memory_or_skip(test_name: &str) -> Option<GpuContext> {
    gpu_or_skip(test_name).filter(|gpu| !skipped_for_want_of_memory_export(gpu))
}

#[test]
fn each_picture_another_program_draws_into_its_shared_texture_converts_texel_for_texel() {
    let Some(gpu) = gpu_that_shares_memory_or_skip(
        "each_picture_another_program_draws_into_its_shared_texture_converts_texel_for_texel",
    ) else {
        return;
    };
    let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let program =
        AProgramThatOpensSharedTextures::start_on_the_graphics_card_of(&gpu.device().inner);
    for (stored_as, registered_as) in [
        (DXGI_FORMAT_B8G8R8A8_UNORM, TextureFormat::Bgra8Unorm),
        (DXGI_FORMAT_R8G8B8A8_UNORM, TextureFormat::Rgba8Unorm),
    ] {
        let (shared, handle) =
            program.make_a_texture_it_shares(PIXEL_WIDTH, PIXEL_HEIGHT, stored_as);
        let source_id = gpu
            .surface_store()
            .expect("the service's store is installed")
            .check_in_a_d3d11_texture_another_program_shares(
                handle,
                (PIXEL_WIDTH, PIXEL_HEIGHT),
                registered_as,
            )
            .expect("the service adopts the shared texture");
        let (_imported, layout) = gpu
            .surface_store()
            .expect("the service's store is installed")
            .lookup_texture(&source_id)
            .expect("the shared texture imports");
        assert_eq!(
            layout,
            streamlib_consumer_rhi::VulkanLayout::GENERAL,
            "an undefined layout lets the driver discard what the program drew"
        );
        let destination_id = a_storage_texture(&gpu, PIXEL_WIDTH, storage_and_copy_usage());
        let registry = EscalateHandleRegistry::new();

        for picture in 0..8 {
            let rgba = rgba_of_picture(picture);
            program.draw(&shared, &texels_as_stored(&rgba, stored_as));
            convert_through_the_escalate_op(
                &gpu,
                &registry,
                &source_id,
                &destination_id,
                bt709_limited(),
            )
            .unwrap_or_else(|refusal| panic!("picture {picture} is refused: {refusal}"));
            assert!(
                read_registered_texture(&gpu, &destination_id) == rgba,
                "picture {picture} of a {registered_as:?} texture converts texel for texel"
            );
        }
        assert!(
            registry
                .surface_color_conversion_session()
                .forget_resolved_surface(&source_id),
            "the session kept the imported texture as a source"
        );
    }
    service.stop();
}

#[test]
fn a_shared_texture_stated_larger_than_it_is_is_refused_naming_both_sizes() {
    let Some(gpu) = gpu_that_shares_memory_or_skip(
        "a_shared_texture_stated_larger_than_it_is_is_refused_naming_both_sizes",
    ) else {
        return;
    };
    let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let program =
        AProgramThatOpensSharedTextures::start_on_the_graphics_card_of(&gpu.device().inner);
    let (_shared, handle) =
        program.make_a_texture_it_shares(PIXEL_WIDTH / 2, PIXEL_HEIGHT, DXGI_FORMAT_B8G8R8A8_UNORM);
    let store = gpu
        .surface_store()
        .expect("the service's store is installed");
    let source_id = store
        .check_in_a_d3d11_texture_another_program_shares(
            handle,
            (PIXEL_WIDTH, PIXEL_HEIGHT),
            TextureFormat::Bgra8Unorm,
        )
        .expect("the service adopts whatever handle it is given");

    let refusal = store
        .lookup_texture(&source_id)
        .map(|_| ())
        .expect_err("a texture read past its end is refused")
        .to_string();
    assert!(
        refusal.contains("stated as 32x16") && refusal.contains("it is 16x16"),
        "{refusal}"
    );
    service.stop();
}
