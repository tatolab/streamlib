// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Three seconds of ffmpeg's test source at 30 a second, 64x36, a keyframe every 15 pictures.

use streamlib_video_bitstream::VideoCodecElementaryStream;

use crate::mp4_take_writer::EncodedPicture;

pub const PICTURES: usize = 90;
pub const PICTURES_BETWEEN_KEYFRAMES: usize = 15;
pub const PICTURE_LASTS_NS: i64 = 33_333_333;

/// Each access unit, which the encoder opened with a delimiter, stamped from `first_shown_at_ns`.
pub fn encoded_test_source(
    codec: VideoCodecElementaryStream,
    first_shown_at_ns: i64,
) -> Vec<EncodedPicture> {
    let (stream, delimiter): (&[u8], &[u8]) = match codec {
        VideoCodecElementaryStream::H264 => (
            include_bytes!("../tests/fixtures/test_source_90_pictures.h264"),
            &[0, 0, 0, 1, 0x09],
        ),
        VideoCodecElementaryStream::H265 => (
            include_bytes!("../tests/fixtures/test_source_90_pictures.h265"),
            &[0, 0, 0, 1, 0x46, 0x01],
        ),
    };
    let mut starts: Vec<usize> = (0..stream.len())
        .filter(|at| stream[*at..].starts_with(delimiter))
        .collect();
    assert_eq!(starts.len(), PICTURES);
    starts.push(stream.len());
    starts
        .windows(2)
        .enumerate()
        .map(|(number, bounds)| EncodedPicture {
            codec,
            access_unit: stream[bounds[0]..bounds[1]].to_vec(),
            keyframe: number.is_multiple_of(PICTURES_BETWEEN_KEYFRAMES),
            timestamp_ns: first_shown_at_ns + number as i64 * PICTURE_LASTS_NS,
        })
        .collect()
}
