// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Main10 clip on a device a codec module owns: its 10-bit SPS gets a
//! Main10 session in place of the 8-bit one, and each picture lands in an
//! exported P010 DMA-BUF holding the 10-bit codes the clip was encoded from —
//! the same bytes the P010 readback hands back. The RGBA readback, which
//! converts 8-bit pictures, refuses the stream by name.
//!
//! The clip (`vulkan_hevc_main10_320x180.access_units`) is a 320x180 card
//! `hevc_vulkan` encoded at QP 2: rows 0–63 hold ten 32-wide bands of luma
//! codes 400..=409, one code apart, over neutral chroma.

use super::owned_device_decode_tests::{
    checked_in_clip_path, decode_the_clip_on_an_owned_device_inspecting_each_picture,
    read_access_unit_clip,
};
use crate::encode::Codec;
use crate::hardware_test_codec_device::owned_video_decode_device_on_the_first_gpu;
use crate::{
    DecodedPictureDelivery, DecodedPictureSampleFormat, ExportedDecodedPictureDmaBuf,
    SimpleDecoder, SimpleDecoderConfig, VideoError,
};

const MAIN10_CLIP: &str = "vulkan_hevc_main10_320x180.access_units";
const FIRST_BAND_CODE: u16 = 400;
const BAND_WIDTH: u32 = 32;
const BAND_ROW: u64 = 32;

/// The 10-bit luma codes of `row` an exported P010 picture holds, read
/// through a CPU mapping of its DMA-BUF.
fn p010_luma_codes_mapped_from_the_exported_dma_buf(
    exported: &ExportedDecodedPictureDmaBuf,
    width: u32,
    row: u64,
) -> Vec<u16> {
    use std::os::fd::AsRawFd as _;
    let byte_count = exported.allocation_byte_size as usize;
    // SAFETY: a read-only shared mapping of the whole allocation, unmapped
    // below before anything else touches the fd.
    let mapping = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            byte_count,
            libc::PROT_READ,
            libc::MAP_SHARED,
            exported.dma_buf_fd.as_raw_fd(),
            0,
        )
    };
    assert_ne!(mapping, libc::MAP_FAILED, "the exported DMA-BUF maps");
    // SAFETY: the mapping spans `byte_count` readable bytes until munmap.
    let mapped = unsafe { std::slice::from_raw_parts(mapping.cast::<u8>(), byte_count) };
    let row_start =
        (exported.plane_offsets_bytes[0] + row * exported.plane_strides_bytes[0]) as usize;
    let codes = mapped[row_start..row_start + width as usize * 2]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|word| u16::from_le_bytes(*word) >> 6)
        .collect();
    // SAFETY: the mapping made above, no longer borrowed.
    unsafe { libc::munmap(mapping, byte_count) };
    codes
}

fn assert_the_bands_hold_their_ten_bit_codes(codes: &[u16], what: &str) {
    for band in 0..(codes.len() as u32 / BAND_WIDTH) {
        let code = codes[(band * BAND_WIDTH + BAND_WIDTH / 2) as usize];
        let expected = FIRST_BAND_CODE + band as u16;
        assert!(
            code.abs_diff(expected) <= 1,
            "{what}: band {band} holds code {code}, encoded as {expected}"
        );
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — needs Vulkan Video decode; set --features hardware-tests"
)]
#[test]
fn a_main10_clip_decodes_into_exported_p010_holding_its_ten_bit_codes() {
    let mut exported_rows = Vec::new();
    let Some(exported_pictures) = decode_the_clip_on_an_owned_device_inspecting_each_picture(
        Codec::H265,
        MAIN10_CLIP,
        DecodedPictureDelivery::TwoPlane420InAnExportedDmaBuf,
        |picture| {
            assert_eq!(
                picture.sample_format,
                DecodedPictureSampleFormat::TenBitP010
            );
            let exported = picture
                .exported_dma_buf
                .as_ref()
                .expect("an exported picture names its DMA-BUF");
            assert_eq!(
                exported.sample_format,
                DecodedPictureSampleFormat::TenBitP010
            );
            assert_eq!(
                exported.plane_strides_bytes,
                [320 * 2, 320 * 2],
                "a P010 row is two bytes a sample"
            );
            let codes =
                p010_luma_codes_mapped_from_the_exported_dma_buf(exported, picture.width, BAND_ROW);
            assert_the_bands_hold_their_ten_bit_codes(&codes, "exported");
            exported_rows.push(codes);
        },
    ) else {
        return;
    };
    assert_eq!(
        (exported_pictures[0].width, exported_pictures[0].height),
        (320, 180)
    );
    let read_back_pictures = decode_the_clip_on_an_owned_device_inspecting_each_picture(
        Codec::H265,
        MAIN10_CLIP,
        DecodedPictureDelivery::ReadBackTwoPlane420,
        |_| {},
    )
    .expect("the device decoded the clip a moment ago");
    for (picture_index, (read_back, exported_codes)) in
        read_back_pictures.iter().zip(&exported_rows).enumerate()
    {
        assert_eq!(
            read_back.sample_format,
            DecodedPictureSampleFormat::TenBitP010
        );
        let row_bytes = read_back.width as usize * 2;
        assert_eq!(
            read_back.data.len(),
            row_bytes * read_back.height as usize * 3 / 2,
            "the P010 readback is the coded picture, two bytes a sample"
        );
        let row_start = BAND_ROW as usize * row_bytes;
        let read_back_codes: Vec<u16> = read_back.data[row_start..row_start + 320 * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|word| u16::from_le_bytes(*word) >> 6)
            .collect();
        assert!(
            read_back_codes == *exported_codes,
            "picture {picture_index}'s exported codes match the codes read back"
        );
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — needs Vulkan Video decode; set --features hardware-tests"
)]
#[test]
fn the_rgba_readback_refuses_a_main10_clip_by_name() {
    let Some(owned_decode_device) = owned_video_decode_device_on_the_first_gpu() else {
        return;
    };
    let mut decoder = SimpleDecoder::new(
        owned_decode_device,
        SimpleDecoderConfig {
            codec: Codec::H265,
            decoded_picture_delivery: DecodedPictureDelivery::ReadBackRgba,
            ..SimpleDecoderConfig::default()
        },
    )
    .expect("a decoder on the owned device");
    let first_access_unit = read_access_unit_clip(&checked_in_clip_path(MAIN10_CLIP))
        .into_iter()
        .next()
        .expect("the clip holds an access unit");
    let refusal = decoder
        .feed(&first_access_unit)
        .expect_err("the RGBA readback converts 8-bit pictures");
    assert!(
        matches!(
            refusal,
            VideoError::ProjectSampleFormatNotDecoded {
                bit_depth_luma: 10,
                ..
            }
        ),
        "{refusal}"
    );
}

/// The 8-bit session a decoder already holds — pre-created at setup, then
/// decoding an 8-bit stream — gives way to a Main10 one when the producer
/// renegotiates to a 10-bit stream, and the 8-bit pictures before keep NV12.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — needs Vulkan Video decode; set --features hardware-tests"
)]
#[test]
fn an_eight_bit_session_gives_way_to_a_main10_one_when_the_stream_turns_ten_bit() {
    let Some(owned_decode_device) = owned_video_decode_device_on_the_first_gpu() else {
        return;
    };
    let mut decoder = SimpleDecoder::new(
        owned_decode_device,
        SimpleDecoderConfig {
            codec: Codec::H265,
            max_width: 320,
            max_height: 192,
            decoded_picture_delivery: DecodedPictureDelivery::TwoPlane420InAnExportedDmaBuf,
            ..SimpleDecoderConfig::default()
        },
    )
    .expect("a decoder on the owned device");
    decoder
        .pre_initialize_session()
        .expect("an 8-bit session is pre-created before any SPS");
    let mut eight_bit_pictures = 0;
    for access_unit in read_access_unit_clip(&checked_in_clip_path(
        "videotoolbox_h265_320x180.access_units",
    )) {
        for picture in decoder.feed(&access_unit).expect("the 8-bit clip decodes") {
            assert_eq!(
                picture.sample_format,
                DecodedPictureSampleFormat::EightBitNv12
            );
            eight_bit_pictures += 1;
        }
    }
    assert!(eight_bit_pictures > 0, "the 8-bit clip decoded pictures");
    decoder.reset();
    let mut ten_bit_pictures = 0;
    for access_unit in read_access_unit_clip(&checked_in_clip_path(MAIN10_CLIP)) {
        for picture in decoder.feed(&access_unit).expect("the Main10 clip decodes") {
            assert_eq!(
                picture.sample_format,
                DecodedPictureSampleFormat::TenBitP010,
                "every picture after the switch is 10-bit"
            );
            let exported = picture.exported_dma_buf.as_ref().expect("exported");
            let codes =
                p010_luma_codes_mapped_from_the_exported_dma_buf(exported, picture.width, BAND_ROW);
            assert_the_bands_hold_their_ten_bit_codes(&codes, "after the switch");
            ten_bit_pictures += 1;
        }
    }
    assert!(
        ten_bit_pictures > 0,
        "the Main10 clip decoded P010 pictures"
    );
}
