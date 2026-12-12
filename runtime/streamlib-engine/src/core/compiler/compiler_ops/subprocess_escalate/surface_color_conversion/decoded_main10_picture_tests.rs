// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Main10 clip decoded by the decoder node's host-side session, its picture
//! taken in as the node takes it in — the buffer adopted as the format the
//! node's intake names, converted into a texture of the pool it names — and
//! converted through `convert_surface_into` over a real device: the texture
//! is `rgba16_float` and holds each pixel's 10-bit codes, `(Y − 64) / 876`
//! for the clip's gray bands.
//!
//! The clip (`vulkan_hevc_main10_320x180.access_units`) is a 320x180 card
//! `hevc_vulkan` encoded at QP 2: rows 0–63 hold ten 32-wide bands of luma
//! codes 400..=409, one code apart, over neutral chroma.

use std::collections::HashMap;
use std::os::fd::{AsFd as _, AsRawFd as _, OwnedFd};
use std::path::Path;
use std::sync::Arc;

use streamlib_consumer_rhi::{OwnedVulkanVideoCodecDevice, VulkanVideoCodecDirection};
use streamlib_owned_device_video_codec_nodes::VideoCodecNodeIdentity;
use streamlib_owned_device_video_codec_nodes::image_frame_on_the_video_port::H273ColorVuiWireNames;
use streamlib_owned_device_video_codec_nodes::video_codec_host_protocol::{
    DecodedPictureSamplesInTheHost, VideoAccessUnitToDecode, VideoDecodeGroupStart,
    VideoPictureDecodedInTheHost,
};
use streamlib_owned_device_video_codec_nodes::video_decode_on_a_device::VideoDecodeOnADevice;
use streamlib_owned_device_video_codec_nodes::video_decoder_settings::VideoDecoderSettings;
use streamlib_owned_device_video_codec_nodes::vulkan_video_decoder::decoded_picture_intake;

use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::tests::{convert_through_the_escalate_op, gpu_or_skip};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestColorInfoAxisNames;
use crate::core::context::GpuContext;
use crate::core::rhi::{
    PixelFormat, PixelPlanesWithinOneAllocation, TextureDescriptor, TextureFormat, TextureUsages,
    VulkanLayout,
};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_unless_this_machine_has,
};
use crate::host_rhi::{HostGpuDeviceExt as _, VulkanAccess, VulkanStage};
use crate::vulkan::rhi::ImageCopyRegion;

const MAIN10_CLIP: &str = "vulkan_hevc_main10_320x180.access_units";
const BAND_COUNT: u32 = 10;
const BAND_WIDTH: u32 = 32;
const BAND_ROW: u32 = 32;
/// The stack the engine spawns a node thread with.
const DECODING_THREAD_STACK_BYTES: usize = 8 * 1024 * 1024;
/// Half a 10-bit code step, `0.5 / 876`: the conversion must land within it.
const HALF_A_TEN_BIT_STEP: f32 = 0.5 / 876.0;

/// Each access unit is stored as its byte count, a big-endian `u32`, then
/// its bytes.
fn read_access_unit_clip(path: &Path) -> Vec<Vec<u8>> {
    let bytes = std::fs::read(path).unwrap_or_else(|failure| panic!("{path:?}: {failure}"));
    let mut access_units = Vec::new();
    let mut rest = bytes.as_slice();
    while let Some((length, after)) = rest.split_first_chunk::<4>() {
        let length = u32::from_be_bytes(*length) as usize;
        access_units.push(after[..length].to_vec());
        rest = &after[length..];
    }
    access_units
}

/// The luma and chroma codes of row `row` of a P010 picture, read through a
/// CPU mapping of the buffer it was decoded into: per column its Y, Cb, Cr.
fn ten_bit_codes_of_a_row(
    dma_buf: &OwnedFd,
    picture: &VideoPictureDecodedInTheHost,
    row: u64,
) -> Vec<[f32; 3]> {
    let byte_count = picture.picture_buffer.allocation_byte_size as usize;
    // SAFETY: a read-only shared mapping of the whole allocation, unmapped
    // below before anything else touches the fd.
    let mapping = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            byte_count,
            libc::PROT_READ,
            libc::MAP_SHARED,
            dma_buf.as_raw_fd(),
            0,
        )
    };
    assert_ne!(
        mapping,
        libc::MAP_FAILED,
        "the decoded picture's DMA-BUF maps"
    );
    // SAFETY: the mapping spans `byte_count` readable bytes until munmap.
    let mapped = unsafe { std::slice::from_raw_parts(mapping.cast::<u8>(), byte_count) };
    let code_at = |offset: u64| {
        let at = offset as usize;
        f32::from(u16::from_le_bytes([mapped[at], mapped[at + 1]]) >> 6)
    };
    let [luma_offset, chroma_offset] = picture.plane_offsets_bytes;
    let [luma_stride, chroma_stride] = picture.plane_strides_bytes;
    let codes = (0..u64::from(picture.width))
        .map(|column| {
            let chroma_at = chroma_offset + (row / 2) * chroma_stride + (column & !1) * 2;
            [
                code_at(luma_offset + row * luma_stride + column * 2),
                code_at(chroma_at),
                code_at(chroma_at + 2),
            ]
        })
        .collect();
    // SAFETY: the mapping made above, no longer borrowed.
    unsafe { libc::munmap(mapping, byte_count) };
    codes
}

/// The RGB a BT.709 limited-range 10-bit `[Y, Cb, Cr]` decodes to, unclamped.
fn bt709_limited_rgb_of_ten_bit_codes([y, cb, cr]: [f32; 3]) -> [f32; 3] {
    let luma = (y - 64.0) / 876.0;
    let blue_difference = (cb - 512.0) / 896.0;
    let red_difference = (cr - 512.0) / 896.0;
    [
        luma + 1.5748 * red_difference,
        luma - 0.187_324 * blue_difference - 0.468_124 * red_difference,
        luma + 1.8556 * blue_difference,
    ]
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1F);
    let mantissa = f32::from(bits & 0x3FF);
    match exponent {
        0 => sign * mantissa * 2f32.powi(-24),
        31 => f32::NAN,
        _ => sign * (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// Row `row` of the registered `rgba16_float` texture, one `[r, g, b]` a
/// column, read with a copy of this test's own.
fn rgb_of_a_row_of_a_registered_rgba16_float_texture(
    gpu: &GpuContext,
    surface_id: &str,
    row: u32,
) -> Vec<[f32; 3]> {
    let registration = gpu
        .producer_registered_texture_for_surface_id(surface_id)
        .expect("the texture is registered in this process");
    let known_layout = registration.current_layout();
    let texture = registration.texture();
    let (width, height) = (texture.width(), texture.height());
    let byte_count = (width * height * 8) as usize;
    let readback = gpu
        .acquire_storage_buffer(
            &crate::core::rhi::TensorStorageBufferLayout::of_bytes(byte_count as u64)
                .expect("a non-zero readback"),
        )
        .expect("readback allocation");
    let mut recorder = gpu
        .create_command_recorder("decoded_main10_picture_test_readback")
        .expect("recorder");
    recorder.begin().expect("begin");
    recorder
        .record_image_barrier(
            texture,
            known_layout,
            VulkanLayout::TRANSFER_SRC_OPTIMAL,
            VulkanStage::ALL_COMMANDS,
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::MEMORY_WRITE,
            VulkanAccess::TRANSFER_READ,
        )
        .expect("to transfer-src");
    recorder
        .record_copy_image_to_buffer(
            texture,
            VulkanLayout::TRANSFER_SRC_OPTIMAL,
            &readback,
            ImageCopyRegion::tightly_packed(width, height),
        )
        .expect("read back");
    recorder
        .record_buffer_barrier(
            &readback,
            VulkanStage::ALL_TRANSFER,
            VulkanStage::HOST,
            VulkanAccess::TRANSFER_WRITE,
            VulkanAccess::HOST_READ,
        )
        .expect("host-read barrier");
    recorder.submit_and_wait().expect("submit the readback");
    // SAFETY: the readback holds `byte_count` bytes the copy above wrote.
    let texels = unsafe { std::slice::from_raw_parts(readback.mapped_ptr(), byte_count) };
    let row_start = (row * width * 8) as usize;
    texels[row_start..row_start + (width * 8) as usize]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|texel| {
            std::array::from_fn(|channel| {
                half_to_f32(u16::from_le_bytes([
                    texel[channel * 2],
                    texel[channel * 2 + 1],
                ]))
            })
        })
        .collect()
}

/// The first picture of the Main10 clip as the decoder node's host-side
/// session hands it out, with the DMA-BUF of its buffer, decoded on an owned
/// device on `gpu`'s GPU — or `None`, having printed the skip line, when the
/// GPU has no Vulkan Video decode. The session is returned too: it holds the
/// picture's buffer until its next decode.
fn first_main10_picture_decoded_by_the_nodes_session(
    gpu: &GpuContext,
) -> Option<(
    VideoDecodeOnADevice,
    VideoPictureDecodedInTheHost,
    Arc<OwnedFd>,
)> {
    let owned_device = OwnedVulkanVideoCodecDevice::new_on_the_device_the_runtime_named(
        gpu.device().vulkan_device().physical_device_uuid(),
        VulkanVideoCodecDirection::Decode,
    );
    if skip_unless_this_machine_has(RigOnlyCapability::VulkanVideo, owned_device.is_ok()) {
        return None;
    }
    let mut session = VideoDecodeOnADevice::open(
        VideoCodecNodeIdentity::H265_DECODER,
        VideoDecoderSettings::default(),
        Arc::new(owned_device.expect("checked above")),
    )
    .expect("the node's decode session opens");
    let clip = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/cross_floor_codec_clips")
        .join(MAIN10_CLIP);
    let mut dma_bufs_sent = HashMap::new();
    for (index, access_unit) in read_access_unit_clip(&clip).into_iter().enumerate() {
        let sent = session
            .decode(&VideoAccessUnitToDecode {
                annex_b_access_unit: access_unit,
                group_start: (index == 0).then_some(VideoDecodeGroupStart::EnteringTheProject),
            })
            .expect("the Main10 access unit decodes");
        let mut dma_bufs = sent.picture_buffer_dma_bufs.into_iter();
        for picture in &sent.decoded.pictures {
            if picture.picture_buffer_is_sent_with_it {
                dma_bufs_sent.insert(
                    (
                        picture.picture_buffer.generation,
                        picture.picture_buffer.slot_index,
                    ),
                    dma_bufs.next().expect("a DMA-BUF for each buffer sent"),
                );
            }
        }
        if let Some(picture) = sent.decoded.pictures.into_iter().next() {
            let dma_buf = Arc::clone(
                &dma_bufs_sent[&(
                    picture.picture_buffer.generation,
                    picture.picture_buffer.slot_index,
                )],
            );
            return Some((session, picture, dma_buf));
        }
    }
    panic!("the Main10 clip decoded no picture");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — needs Vulkan Video decode; set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_main10_picture_the_decoder_node_takes_in_converts_into_rgba16_float_holding_its_codes() {
    // A debug build's decoder is a few hundred KiB a stack copy, and this
    // test holds several; a node thread's stack holds them.
    let on_a_node_threads_stack = std::thread::Builder::new()
        .stack_size(DECODING_THREAD_STACK_BYTES)
        .spawn(decode_a_main10_picture_and_convert_it_into_rgba16_float)
        .expect("a thread to decode on");
    if let Err(panic) = on_a_node_threads_stack.join() {
        std::panic::resume_unwind(panic);
    }
}

fn decode_a_main10_picture_and_convert_it_into_rgba16_float() {
    let Some(gpu) = gpu_or_skip(
        "a_main10_picture_the_decoder_node_takes_in_converts_into_rgba16_float_holding_its_codes",
    ) else {
        return;
    };
    let Some((_session, picture, dma_buf)) =
        first_main10_picture_decoded_by_the_nodes_session(&gpu)
    else {
        return;
    };
    assert_eq!(picture.samples, DecodedPictureSamplesInTheHost::TenBitP010);
    let intake = decoded_picture_intake(&picture);
    let pixel_format = PixelFormat::parse_wire_name(intake.layout.pixel_format_wire_name)
        .expect("the intake names a pixel format");
    assert_eq!(pixel_format, PixelFormat::P010VideoRange);
    let texture_format = TextureFormat::from_wire_name(intake.output_pool.texture_format)
        .expect("the intake names a texture format");
    assert_eq!(texture_format, TextureFormat::Rgba16Float);
    let color = H273ColorVuiWireNames::of_h273_color_vui(&picture.color_vui);
    assert_eq!(
        (color.matrix, color.range),
        (Some("bt709"), Some("limited")),
        "the clip's color, which the expected values decode by"
    );

    let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let planes = PixelPlanesWithinOneAllocation::new(
        pixel_format,
        intake.layout.width,
        intake.layout.height,
        picture.picture_buffer.allocation_byte_size,
        intake.layout.plane_offsets_bytes.to_vec(),
        intake.layout.plane_strides_bytes.to_vec(),
        true,
    )
    .expect("the decoded picture's layout fits its buffer");
    let source_id = gpu
        .surface_store()
        .expect("the service's store is installed")
        .check_in_a_foreign_dma_buf_fd_with_a_pixel_plane_layout(
            dma_buf
                .as_fd()
                .try_clone_to_owned()
                .expect("a duplicate of the DMA-BUF"),
            picture.picture_buffer.allocation_byte_size,
            pixel_format,
            intake.layout.width,
            intake.layout.height,
            &planes,
        )
        .expect("the service adopts the decoded picture's DMA-BUF");
    let destination = gpu
        .device()
        .create_texture(
            &TextureDescriptor::new(intake.layout.width, intake.layout.height, texture_format)
                .with_usage(
                    TextureUsages::STORAGE_BINDING
                        | TextureUsages::TEXTURE_BINDING
                        | TextureUsages::COPY_SRC,
                ),
        )
        .expect("a texture of the pool's format");
    let destination_id = uuid::Uuid::new_v4().to_string();
    gpu.register_texture_with_layout(&destination_id, destination, VulkanLayout::UNDEFINED);

    convert_through_the_escalate_op(
        &gpu,
        &EscalateHandleRegistry::new(),
        &source_id,
        &destination_id,
        EscalateRequestColorInfoAxisNames {
            primaries: color.primaries.map(str::to_owned),
            transfer: color.transfer.map(str::to_owned),
            matrix: color.matrix.map(str::to_owned),
            range: color.range.map(str::to_owned),
        },
    )
    .expect("the decoded P010 picture converts into the rgba16_float texture");

    let codes = ten_bit_codes_of_a_row(&dma_buf, &picture, u64::from(BAND_ROW));
    let converted =
        rgb_of_a_row_of_a_registered_rgba16_float_texture(&gpu, &destination_id, BAND_ROW);
    for column in 0..(BAND_COUNT * BAND_WIDTH) as usize {
        let expected = bt709_limited_rgb_of_ten_bit_codes(codes[column]);
        for channel in 0..3 {
            let value = converted[column][channel];
            assert!(
                (value - expected[channel]).abs() < HALF_A_TEN_BIT_STEP,
                "column {column} channel {channel}: {value} vs {} from codes {:?}",
                expected[channel],
                codes[column]
            );
        }
    }
    for band in 0..BAND_COUNT {
        let column = (band * BAND_WIDTH + BAND_WIDTH / 2) as usize;
        let luma_code = codes[column][0];
        assert!(
            (luma_code - f32::from(400 + band as u16)).abs() <= 1.0,
            "band {band} decoded luma code {luma_code}"
        );
        let gray = (luma_code - 64.0) / 876.0;
        assert!(
            (converted[column][1] - gray).abs() < 3.0 * HALF_A_TEN_BIT_STEP,
            "band {band}: green {} vs (code − 64) / 876 = {gray}",
            converted[column][1]
        );
    }
    service.stop();
}
