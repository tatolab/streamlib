// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A viewed frame's display staging on Windows, opened as a window does: by its shared handle, on
//! a Direct3D 11 device of its own. GPU-gated: each skips when no device is present.

use std::os::windows::io::AsRawHandle as _;

use streamlib_surface_client::ViewedFrameReadBy;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};

use super::*;
use crate::core::context::TextureAccessLeft;
use crate::core::rhi::PixelBuffer;
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::core::test_support::a_program_that_opens_shared_d3d11_textures::AProgramThatOpensSharedTextures;

const FRAME_WIDTH: u32 = 70;
const FRAME_HEIGHT: u32 = 34;

/// Every byte of a frame, none like its neighbors', starting at `first`.
fn bytes_of_a_frame_starting_at(first: u8, byte_len: usize) -> Vec<u8> {
    (0..byte_len)
        .map(|index| first.wrapping_add((index % 251) as u8))
        .collect()
}

fn write_every_byte_of(buffer: &PixelBuffer, bytes: &[u8]) {
    let mapped = buffer.plane_base_address(0);
    assert!(!mapped.is_null(), "a pooled frame is mapped");
    assert_eq!(buffer.plane_size(0) as usize, bytes.len());
    // SAFETY: the mapping holds the plane, whose size was checked.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped, bytes.len()) };
}

fn gpu_context_or_skip() -> Option<GpuContext> {
    GpuContext::init_for_platform()
        .inspect_err(|unavailable| println!("skipping: no GPU device ({unavailable})"))
        .ok()
}

#[test]
fn another_program_opens_a_viewed_frames_texture_and_reads_what_the_engine_drew_frame_after_frame()
{
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    if crate::core::test_support::skipped_for_want_of_memory_export(&gpu) {
        return;
    }
    let surface_share = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let window =
        AProgramThatOpensSharedTextures::start_on_the_graphics_card_of(&gpu.device().inner);
    for (pixel_format, bytes_per_pixel, format_opened) in [
        (PixelFormat::Rgba32, 4, DXGI_FORMAT_R8G8B8A8_UNORM),
        (PixelFormat::Bgra32, 4, DXGI_FORMAT_B8G8R8A8_UNORM),
        (PixelFormat::Rgba16Float, 8, DXGI_FORMAT_R16G16B16A16_FLOAT),
    ] {
        for first_byte in 0..8 {
            let (pool_id, frame) = gpu
                .acquire_pixel_buffer(FRAME_WIDTH, FRAME_HEIGHT, pixel_format)
                .expect("a pooled frame");
            // A half float whose exponent bits are all set is a NaN, which a copy may rewrite.
            let frame_bytes: Vec<u8> = bytes_of_a_frame_starting_at(
                first_byte,
                (FRAME_WIDTH * FRAME_HEIGHT) as usize * bytes_per_pixel,
            )
            .into_iter()
            .map(|byte| {
                if bytes_per_pixel == 8 {
                    byte & 0x3f
                } else {
                    byte
                }
            })
            .collect();
            write_every_byte_of(&frame, &frame_bytes);
            let import_id = gpu
                .surface_share_id_a_viewer_reads_the_frame_through(
                    &pool_id.to_string(),
                    ViewedFrameReadBy::DisplayImport,
                    None,
                )
                .expect("the frame is copied for a window");
            let registered = surface_share
                .state
                .get_surface_planes(&import_id)
                .expect("the service holds the texture's registration");
            assert_eq!(registered.handle_type, "d3d11_texture");
            let [texture_handle] = registered.plane_handles.as_slice() else {
                panic!("a Direct3D 11 texture crosses as one handle");
            };
            let (format, rows) =
                window.read(HANDLE(texture_handle.as_raw_handle()), bytes_per_pixel);
            assert_eq!(format, format_opened);
            assert!(
                rows == frame_bytes,
                "{pixel_format:?} frame {first_byte} reads as the engine drew it"
            );
        }
    }
    surface_share.stop();
}

/// An sRGB-encoded texture crosses with its texels as stored, in the format without the encoding.
#[test]
fn a_viewed_srgb_texture_crosses_with_its_stored_texels() {
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    if crate::core::test_support::skipped_for_want_of_memory_export(&gpu) {
        return;
    }
    let surface_share = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let viewed_texture = gpu
        .device()
        .create_texture(
            &TextureDescriptor::new(FRAME_WIDTH, FRAME_HEIGHT, TextureFormat::Bgra8UnormSrgb)
                .with_usage(
                    TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST
                        | TextureUsages::TEXTURE_BINDING,
                ),
        )
        .expect("the viewed texture");
    let surface_id = uuid::Uuid::new_v4().to_string();
    gpu.register_texture_left_as(
        &surface_id,
        viewed_texture.clone(),
        TextureAccessLeft::never_written(),
    );
    let (_, upload_source) = gpu
        .acquire_pixel_buffer(FRAME_WIDTH, FRAME_HEIGHT, PixelFormat::Bgra32)
        .expect("the frame's upload source");
    let frame_bytes = bytes_of_a_frame_starting_at(9, (FRAME_WIDTH * FRAME_HEIGHT * 4) as usize);
    write_every_byte_of(&upload_source, &frame_bytes);
    gpu.copy_pixel_buffer_to_texture(
        &upload_source,
        &viewed_texture,
        &surface_id,
        FRAME_WIDTH,
        FRAME_HEIGHT,
    )
    .expect("the viewed frame is drawn");

    let import_id = gpu
        .surface_share_id_a_viewer_reads_the_frame_through(
            &surface_id,
            ViewedFrameReadBy::DisplayImport,
            None,
        )
        .expect("the frame is copied for a window");
    let registered = surface_share
        .state
        .get_surface_planes(&import_id)
        .expect("the service holds the texture's registration");
    let texture_handle = &registered.plane_handles[0];
    let (format, rows) =
        AProgramThatOpensSharedTextures::start_on_the_graphics_card_of(&gpu.device().inner)
            .read(HANDLE(texture_handle.as_raw_handle()), 4);
    assert_eq!(format, DXGI_FORMAT_B8G8R8A8_UNORM);
    assert!(
        rows == frame_bytes,
        "the sRGB texture's stored texels cross as they are"
    );
    surface_share.stop();
}

/// A window opens no 32-bit float texture, so the frame is refused by name and the viewer reads it
/// by the CPU instead.
#[test]
fn a_frame_in_a_format_no_window_opens_is_refused_by_name() {
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    let surface_share = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let (pool_id, _frame) = gpu
        .acquire_pixel_buffer(FRAME_WIDTH, FRAME_HEIGHT, PixelFormat::R32Float)
        .expect("a pooled frame");
    let refusal = gpu
        .surface_share_id_a_viewer_reads_the_frame_through(
            &pool_id.to_string(),
            ViewedFrameReadBy::DisplayImport,
            None,
        )
        .expect_err("no window opens a one-channel float texture");
    assert!(refusal.to_string().contains("r32_float"), "{refusal}");
    surface_share.stop();
}
