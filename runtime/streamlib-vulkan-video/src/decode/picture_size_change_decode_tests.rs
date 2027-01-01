// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One decoder fed a stream whose pictures grow, then shrink: every picture
//! is decoded at its own size, holding the luma it was encoded with.

use crate::hardware_test_codec_device::{
    owned_video_decode_device_on_the_first_gpu, owned_video_encode_device_on_the_first_gpu,
};
use crate::times_on_a_video_queue::tests::assert_a_picture_is_timed_where_its_queue_writes_times;
use crate::{
    Codec, DecodedPictureDelivery, SimpleDecodedFrame, SimpleDecoder, SimpleDecoderConfig,
    SimpleEncoder, SimpleEncoderConfig,
};

const FRAMES_AT_EACH_SIZE: usize = 3;

/// How far a decoded sample may sit from the flat one encoded.
const LARGEST_CODING_ERROR: u8 = 8;

/// Flat gray pictures of one size.
struct PicturesOfOneSize {
    width: u32,
    height: u32,
    limited_range_luma: u8,
}

/// A stream that starts, grows, shrinks below where it started and grows
/// again, each size at a luma of its own. Every side is whole 64-sample coding
/// blocks: the encoder's raw NV12 upload leaves the padding of any other undefined.
const SIZES_THE_STREAM_TAKES: [PicturesOfOneSize; 4] = [
    PicturesOfOneSize {
        width: 640,
        height: 384,
        limited_range_luma: 70,
    },
    PicturesOfOneSize {
        width: 1280,
        height: 704,
        limited_range_luma: 110,
    },
    PicturesOfOneSize {
        width: 320,
        height: 256,
        limited_range_luma: 150,
    },
    PicturesOfOneSize {
        width: 640,
        height: 384,
        limited_range_luma: 190,
    },
];

/// The access units `size`'s pictures encode to, on a session of their own;
/// `None` on a GPU with no encoder.
fn encoded(codec: Codec, size: &PicturesOfOneSize) -> Option<Vec<Vec<u8>>> {
    let owned_encode_device = owned_video_encode_device_on_the_first_gpu()?;
    let encode_queue = owned_encode_device.video_encode_queue()?;
    let mut encoder = SimpleEncoder::new(
        owned_encode_device.clone(),
        SimpleEncoderConfig {
            width: size.width,
            height: size.height,
            fps: 30,
            codec,
            encoder_use: crate::EncoderUse::LiveStream,
            prepend_header_to_idr: Some(true),
            ..SimpleEncoderConfig::default()
        },
    )
    .expect("an encode session on the owned device");
    let luma_sample_count = (size.width * size.height) as usize;
    let mut nv12_picture = vec![size.limited_range_luma; luma_sample_count];
    nv12_picture.resize(luma_sample_count * 3 / 2, 128);
    let mut packets = Vec::new();
    for _ in 0..FRAMES_AT_EACH_SIZE {
        packets.extend(
            encoder
                .submit_frame(&nv12_picture, None)
                .expect("the picture encodes"),
        );
    }
    packets.extend(encoder.finish().expect("the last pictures encode"));
    for packet in &packets {
        assert_a_picture_is_timed_where_its_queue_writes_times(
            owned_encode_device.as_ref(),
            encode_queue.queue_family_index,
            packet.time_on_the_encoder,
        );
    }
    Some(packets.into_iter().map(|packet| packet.data).collect())
}

fn assert_the_picture_is_the_flat_one_encoded(
    picture: &SimpleDecodedFrame,
    size: &PicturesOfOneSize,
    which: &str,
) {
    let bytes_per_pixel = if picture.is_rgba { 4 } else { 1 };
    let row_bytes = picture.width as usize * bytes_per_pixel;
    if picture.is_rgba {
        assert_eq!(
            (picture.width, picture.height),
            (size.width, size.height),
            "{which}: the RGBA picture is the one encoded, cropped to its own size"
        );
    } else {
        assert!(
            picture.width >= size.width && picture.height >= size.height,
            "{which}: the coded picture covers the one encoded, and it is {}x{}",
            picture.width,
            picture.height
        );
    }
    let shown_row_bytes = size.width as usize * bytes_per_pixel;
    let expected = if picture.is_rgba {
        ((f32::from(size.limited_range_luma) - 16.0) * 255.0 / 219.0).round() as u8
    } else {
        size.limited_range_luma
    };
    for row in [0, size.height as usize / 2, size.height as usize - 1] {
        let shown_row = &picture.data[row * row_bytes..row * row_bytes + shown_row_bytes];
        let farthest_off = shown_row
            .chunks_exact(bytes_per_pixel)
            .map(|pixel| pixel[0].abs_diff(expected))
            .max();
        assert!(
            farthest_off.is_some_and(|off| off <= LARGEST_CODING_ERROR),
            "{which}: row {row} strays {farthest_off:?} from {expected}"
        );
    }
}

fn a_stream_that_changes_size_decodes_at_each(
    codec: Codec,
    decoded_picture_delivery: DecodedPictureDelivery,
    (max_width, max_height): (u32, u32),
) {
    let decoded_as = format!("{codec:?} {decoded_picture_delivery:?} in {max_width}x{max_height}");
    let Some(decode_device) = owned_video_decode_device_on_the_first_gpu() else {
        return;
    };
    let mut decoder = SimpleDecoder::new(
        decode_device,
        SimpleDecoderConfig {
            codec,
            max_width,
            max_height,
            decoded_picture_delivery,
            ..SimpleDecoderConfig::default()
        },
    )
    .expect("a decoder on the owned device");
    for (size_index, size) in SIZES_THE_STREAM_TAKES.iter().enumerate() {
        let Some(access_units) = encoded(codec, size) else {
            return;
        };
        let pictures: Vec<_> = access_units
            .iter()
            .flat_map(|access_unit| decoder.feed(access_unit).expect("the access unit decodes"))
            .collect();
        assert_eq!(pictures.len(), access_units.len());
        for (picture_index, picture) in pictures.iter().enumerate() {
            assert_the_picture_is_the_flat_one_encoded(
                picture,
                size,
                &format!("{decoded_as} size {size_index} picture {picture_index}"),
            );
        }
    }
}

const WITHOUT_A_CONFIGURED_EXTENT: (u32, u32) = (0, 0);

/// Larger than the first size and smaller than the second.
const AN_EXTENT_THE_STREAM_OUTGROWS: (u32, u32) = (800, 480);

fn a_stream_that_changes_size_decodes_at_each_however_it_is_decoded(codec: Codec) {
    for configured_extent in [WITHOUT_A_CONFIGURED_EXTENT, AN_EXTENT_THE_STREAM_OUTGROWS] {
        for delivery in [
            DecodedPictureDelivery::ReadBackTwoPlane420,
            DecodedPictureDelivery::ReadBackRgba,
        ] {
            a_stream_that_changes_size_decodes_at_each(codec, delivery, configured_extent);
        }
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — needs Vulkan Video encode and decode; set --features hardware-tests"
)]
#[test]
fn an_h264_stream_that_changes_size_decodes_at_each() {
    a_stream_that_changes_size_decodes_at_each_however_it_is_decoded(Codec::H264);
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — needs Vulkan Video encode and decode; set --features hardware-tests"
)]
#[test]
fn an_h265_stream_that_changes_size_decodes_at_each() {
    a_stream_that_changes_size_decodes_at_each_however_it_is_decoded(Codec::H265);
}
