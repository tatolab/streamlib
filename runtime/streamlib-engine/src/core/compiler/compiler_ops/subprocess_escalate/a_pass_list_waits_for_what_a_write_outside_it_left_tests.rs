// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list submitted behind a write made outside any pass list that
//! nothing has waited for: what the writer noted it left the texture in is
//! all the list waits on, and synchronization validation finds no hazard
//! between the two.

use super::handle_escalate_op;
use super::handle_lifecycle::EscalateHandleRegistry;
use crate::core::compiler::compiler_ops::subprocess_escalate::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestColorInfoAxisNames, EscalateRequestConvertSurfaceInto,
    EscalateRequestCopyDeviceExportStagingBackToSurface, EscalateRequestRefillDeviceExportStaging,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::{
    EscalateRequest, EscalateResponse,
};
use crate::core::context::gpu_context::one_pass_over_a_surface_test_fixture::OnePassOverASurface;
use crate::core::context::{GpuContext, GpuContextLimitedAccess, TextureAccessLeft};
use crate::core::rhi::{
    PixelFormat, Texture, TextureDescriptor, TextureFormat, TextureUsages, VulkanLayout,
};
use crate::core::test_support::LiveSurfaceShareServiceForATest;

const SIDE: u32 = 32;
const SURFACE_ID: &str = "a-texture-written-outside-a-pass-list";

/// The engine's context, and a texture registered under [`SURFACE_ID`] that
/// nothing has written, and whose memory cannot leave the process.
fn a_texture_nothing_has_written() -> Option<(GpuContext, Texture)> {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a pass list behind a write outside it: no GPU — skipping");
        return None;
    };
    let texture = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                TextureUsages::TEXTURE_BINDING
                    | TextureUsages::STORAGE_BINDING
                    | TextureUsages::COPY_SRC
                    | TextureUsages::COPY_DST,
            ),
        )
        .expect("a texture");
    gpu.register_texture_left_as(
        SURFACE_ID,
        texture.clone(),
        TextureAccessLeft::never_written(),
    );
    Some((gpu, texture))
}

/// Clear the texture to red in a list of its own, which leaves it in the
/// layout a transfer writes in, and answer its texels.
fn clear_to_red(gpu: &GpuContext) -> Vec<u8> {
    let clear = OnePassOverASurface::clearing(gpu, SURFACE_ID, [1.0, 0.0, 0.0, 1.0]);
    clear.finish(clear.submit());
    [255, 0, 0, 255].repeat((SIDE * SIDE) as usize)
}

/// RGBA8 texels differing from pixel to pixel.
fn distinct_texels() -> Vec<u8> {
    (0..SIDE * SIDE * 4).map(|at| (at % 251) as u8).collect()
}

/// Copy [`distinct_texels`] into the texture, and answer them.
fn upload_distinct_texels(gpu: &GpuContext, texture: &Texture) -> Vec<u8> {
    let texels = distinct_texels();
    let (_pool_id, uploaded_from) = gpu
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
        .expect("a pixel buffer");
    uploaded_from
        .write_this_plane_from(0, &texels)
        .expect("the pixel buffer is written");
    gpu.copy_pixel_buffer_to_texture(&uploaded_from, texture, SURFACE_ID, SIDE, SIDE)
        .expect("the upload");
    texels
}

/// Answer `request`, refused as a test failure.
fn answered(gpu: &GpuContext, registry: &EscalateHandleRegistry, request: EscalateRequest) {
    let response = handle_escalate_op(
        &GpuContextLimitedAccess::new(gpu.clone()),
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        request,
    )
    .expect("a request that always produces a response");
    assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
}

fn a_conversion(source_surface_id: &str, destination_surface_id: &str) -> EscalateRequest {
    EscalateRequest::ConvertSurfaceInto(EscalateRequestConvertSurfaceInto {
        request_id: "convert".into(),
        source_surface_id: source_surface_id.into(),
        destination_surface_id: destination_surface_id.into(),
        ycbcr_side_color: EscalateRequestColorInfoAxisNames {
            primaries: Some("bt709".into()),
            transfer: Some("bt709".into()),
            matrix: Some("bt709".into()),
            range: Some("limited".into()),
        },
    })
}

/// A list sampling a texture a pixel buffer was just copied into draws
/// the pixel buffer's bytes.
///
/// Fail-without-fix: leave the registration as it was before the copy, and
/// the list's barrier names the layout the clear before it left.
#[test]
fn a_list_samples_what_a_pixel_buffer_copy_writes() {
    let Some((gpu, texture)) = a_texture_nothing_has_written() else {
        return;
    };
    clear_to_red(&gpu);
    let sampling = OnePassOverASurface::sampling(&gpu, SURFACE_ID);
    let uploaded = sampling
        .run_behind_a_write_nothing_waited_for(0, || upload_distinct_texels(&gpu, &texture));
    assert_eq!(sampling.sampled_texels(), uploaded);
}

/// A list samples a pixel buffer's bytes from the texture it was uploaded and
/// registered as, and from the texture its own id resolves to.
///
/// Fail-without-fix: register either texture as never written, and it is not
/// left where the list samples it. The upload has completed by then, so there
/// is no hazard to find, and a driver may keep the texels all the same.
#[test]
fn a_list_samples_a_pixel_buffer_uploaded_as_a_texture() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a pass list over an uploaded pixel buffer: no GPU — skipping");
        return;
    };
    let texels = distinct_texels();
    let (pool_id, pixel_buffer) = gpu
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
        .expect("a pixel buffer");
    pixel_buffer
        .write_this_plane_from(0, &texels)
        .expect("the pixel buffer is written");
    gpu.upload_pixel_buffer_as_texture(SURFACE_ID, &pixel_buffer, SIDE, SIDE)
        .expect("the upload");
    let pixel_buffer_id = pool_id.to_string();
    let resolved = gpu
        .resolve_texture_registration_by_surface_id(&pixel_buffer_id, None, SIDE, SIDE)
        .expect("the pixel buffer's id resolves to a texture");
    let uploaded = gpu
        .resolve_texture_registration_by_surface_id(SURFACE_ID, None, SIDE, SIDE)
        .expect("the uploaded texture");
    for registration in [&uploaded, &resolved] {
        assert_eq!(
            registration.access_left(),
            TextureAccessLeft::visible_to_every_later_command(
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL
            )
        );
    }
    for sampling in [
        OnePassOverASurface::sampling(&gpu, SURFACE_ID),
        OnePassOverASurface::sampling_the_texture_registered_as(&gpu, &pixel_buffer_id, resolved),
    ] {
        sampling.finish(sampling.submit());
        assert_eq!(sampling.sampled_texels(), texels);
    }
}

/// A list samples a float pixel buffer's own pixels from the float texture its
/// id resolves to.
///
/// Fail-without-fix: make that texture 8-bit, and the list samples the bytes
/// of the first half of the buffer's rows as if they were pixels.
#[test]
fn a_list_samples_a_float_pixel_buffer_from_a_float_texture() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a pass list over a float pixel buffer: no GPU — skipping");
        return;
    };
    const ONE_AS_A_HALF_FLOAT: u16 = 0x3c00;
    let is_lit = |channel: u32| channel % 4 == 3 || channel % 7 < 3;
    let channels = SIDE * SIDE * 4;
    let half_floats: Vec<u8> = (0..channels)
        .flat_map(|channel| {
            let half_float = if is_lit(channel) {
                ONE_AS_A_HALF_FLOAT
            } else {
                0
            };
            half_float.to_ne_bytes()
        })
        .collect();
    let (pool_id, pixel_buffer) = gpu
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba16Float)
        .expect("a pixel buffer");
    pixel_buffer
        .write_this_plane_from(0, &half_floats)
        .expect("the pixel buffer is written");
    let pixel_buffer_id = pool_id.to_string();
    let resolved = gpu
        .resolve_texture_registration_by_surface_id(&pixel_buffer_id, None, SIDE, SIDE)
        .expect("the pixel buffer's id resolves to a texture");
    assert_eq!(resolved.texture().format(), TextureFormat::Rgba16Float);
    let sampling =
        OnePassOverASurface::sampling_the_texture_registered_as(&gpu, &pixel_buffer_id, resolved);
    sampling.finish(sampling.submit());
    let drawn: Vec<u8> = (0..channels)
        .map(|channel| if is_lit(channel) { 255 } else { 0 })
        .collect();
    assert_eq!(sampling.sampled_texels(), drawn);
}

/// A list sampling the texture a color conversion just wrote draws the
/// converted picture: white, as the YUYV frame is.
///
/// Fail-without-fix: leave the destination's registration as it was before
/// the conversion, and the list's barrier names the layout the clear before
/// it left.
#[test]
fn a_list_samples_what_a_color_conversion_writes() {
    let Some((gpu, _texture)) = a_texture_nothing_has_written() else {
        return;
    };
    clear_to_red(&gpu);
    const LIMITED_RANGE_WHITE_YUYV: [u8; 4] = [235, 128, 235, 128];
    let (white_frame_id, white_frame) = gpu
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Yuyv422)
        .expect("a pooled YUYV frame");
    white_frame
        .write_this_plane_from(
            0,
            &LIMITED_RANGE_WHITE_YUYV.repeat((SIDE * SIDE / 2) as usize),
        )
        .expect("the frame is written");
    let registry = EscalateHandleRegistry::new();
    let sampling = OnePassOverASurface::sampling(&gpu, SURFACE_ID);
    sampling.run_behind_a_write_nothing_waited_for(0, || {
        answered(
            &gpu,
            &registry,
            a_conversion(&white_frame_id.to_string(), SURFACE_ID),
        )
    });
    assert_eq!(
        sampling.sampled_texels(),
        vec![255; (SIDE * SIDE * 4) as usize]
    );
}

/// A list sampling a texture a color conversion just sampled finds it in the
/// layout the conversion moved it to, holding what it held.
///
/// Fail-without-fix: leave the source's registration as it was before the
/// conversion, and the list's barrier names the layout the clear before it
/// left.
#[test]
fn a_list_samples_a_texture_a_color_conversion_read() {
    let Some((gpu, _texture)) = a_texture_nothing_has_written() else {
        return;
    };
    let red = clear_to_red(&gpu);
    let (yuyv_id, _yuyv) = gpu
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Yuyv422)
        .expect("a YUYV destination");
    let registry = EscalateHandleRegistry::new();
    let sampling = OnePassOverASurface::sampling(&gpu, SURFACE_ID);
    sampling.run_behind_a_write_nothing_waited_for(0, || {
        answered(
            &gpu,
            &registry,
            a_conversion(SURFACE_ID, &yuyv_id.to_string()),
        )
    });
    assert_eq!(sampling.sampled_texels(), red);
}

/// A list clearing a texture a device-export staging was just refilled from
/// waits for the refill, and one sampling a texture a staging was just copied
/// back into draws the staging's bytes.
///
/// Fail-without-fix: leave the registration as it was before the refill, and
/// it still says nothing wrote the texture. Only a texture nothing had written
/// shows it: a staging copy brings any other back to the layout it found it
/// in. The validation layer reports nothing either way: the refill ends in a
/// layout transition, and a list finding the texture never written begins
/// with another.
#[test]
fn a_list_waits_for_a_staging_copy() {
    let Some((gpu, texture)) = a_texture_nothing_has_written() else {
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let refill = || {
        answered(
            &gpu,
            &registry,
            EscalateRequest::RefillDeviceExportStaging(EscalateRequestRefillDeviceExportStaging {
                request_id: "refill".into(),
                surface_id: SURFACE_ID.into(),
            }),
        )
    };
    refill();
    assert_eq!(
        gpu.producer_registered_texture_for_surface_id(SURFACE_ID)
            .expect("the texture is registered")
            .access_left(),
        TextureAccessLeft::visible_to_every_later_command(VulkanLayout::GENERAL)
    );
    let clear = OnePassOverASurface::clearing(&gpu, SURFACE_ID, [0.0; 4]);
    clear.run_behind_a_write_nothing_waited_for(0, refill);

    let texels = upload_distinct_texels(&gpu, &texture);
    refill();
    let sampling = OnePassOverASurface::sampling(&gpu, SURFACE_ID);
    sampling.run_behind_a_write_nothing_waited_for(0, || {
        answered(
            &gpu,
            &registry,
            EscalateRequest::CopyDeviceExportStagingBackToSurface(
                EscalateRequestCopyDeviceExportStagingBackToSurface {
                    request_id: "copy-back".into(),
                    surface_id: SURFACE_ID.into(),
                },
            ),
        )
    });
    assert_eq!(sampling.sampled_texels(), texels);
}

/// A list sampling a texture just acquired back from a helper that released
/// it waits for the acquire. The helper released it in the layout the list
/// samples in, so the acquire's own barrier is all the list waits on.
///
/// Fail-without-fix: leave the registration as it was before the acquire, and
/// the list's barrier names the layout the clear before it left. Make the
/// acquire visible to fewer than every later command, and the list reads
/// before its layout transition is done.
#[test]
fn a_list_samples_a_texture_acquired_back() {
    let Some((gpu, _texture)) = a_texture_nothing_has_written() else {
        return;
    };
    clear_to_red(&gpu);
    let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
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
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL.0,
            )
            .expect("the release is recorded"),
        "the helper holding a lease released the texture"
    );
    let sampling = OnePassOverASurface::sampling(&gpu, SURFACE_ID);
    sampling
        .run_behind_a_write_nothing_waited_for(0, || {
            gpu.acquire_the_registered_texture_a_check_out_holder_released(SURFACE_ID)
        })
        .expect("the texture is acquired back");
    service.stop();
}
