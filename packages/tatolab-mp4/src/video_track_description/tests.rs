// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use mp4_atom::{Codec, Colr};

use streamlib_video_bitstream::annex_b_access_unit::parameter_sets_of_annex_b_access_unit;

use super::*;
use crate::encoded_test_source::encoded_test_source;

const BT709_LIMITED_RANGE: Colr = Colr::Nclx {
    colour_primaries: 1,
    transfer_characteristics: 1,
    matrix_coefficients: 1,
    full_range_flag: false,
};

fn description_of_the_test_source(codec: VideoCodecElementaryStream) -> VideoTrackDescription {
    let keyframe = &encoded_test_source(codec, 0)[0].access_unit;
    VideoTrackDescription::of_a_keyframe(
        codec,
        parameter_sets_of_annex_b_access_unit(keyframe, codec),
    )
    .unwrap()
}

#[test]
fn an_h264_track_states_its_size_its_color_and_its_parameter_sets() {
    let description = description_of_the_test_source(VideoCodecElementaryStream::H264);

    assert_eq!((description.width, description.height), (64, 36));
    let Codec::Avc1(entry) = description.sample_entry() else {
        panic!("H.264 is written as avc1");
    };
    assert_eq!(entry.colr, [BT709_LIMITED_RANGE]);
    assert_eq!(entry.avcc.sequence_parameter_sets.len(), 1);
    assert_eq!(entry.avcc.picture_parameter_sets.len(), 1);
    assert_eq!(
        entry.avcc.avc_profile_indication,
        entry.avcc.sequence_parameter_sets[0][1]
    );
    let format = entry.avcc.ext.expect("the High profile states its format");
    assert_eq!(
        (
            format.chroma_format,
            format.bit_depth_luma,
            format.bit_depth_chroma
        ),
        (1, 8, 8)
    );
}

#[test]
fn an_h265_track_states_its_size_its_color_and_its_profile() {
    let description = description_of_the_test_source(VideoCodecElementaryStream::H265);

    assert_eq!((description.width, description.height), (64, 36));
    let Codec::Hvc1(entry) = description.sample_entry() else {
        panic!("H.265 is written as hvc1, the form QuickTime opens");
    };
    const MAIN_PROFILE: u8 = 1;
    assert_eq!(entry.colr, [BT709_LIMITED_RANGE]);
    assert_eq!(entry.hvcc.general_profile_idc, MAIN_PROFILE);
    assert_eq!(entry.hvcc.chroma_format_idc, 1);
    assert_eq!(entry.hvcc.bit_depth_luma_minus8, 0);
    assert_eq!(
        entry
            .hvcc
            .arrays
            .iter()
            .map(|array| (array.nal_unit_type, array.nalus.len()))
            .collect::<Vec<_>>(),
        [(32, 1), (33, 1), (34, 1)]
    );
}

#[test]
fn what_is_not_an_encoders_keyframe_is_refused_by_name() {
    let read = |bytes: &[u8]| {
        let codec = VideoCodecElementaryStream::H264;
        VideoTrackDescription::of_a_keyframe(
            codec,
            parameter_sets_of_annex_b_access_unit(bytes, codec),
        )
    };

    assert_eq!(
        read(b"\0\0\0\x01\x65picture"),
        Err(EncodedVideoRefusal::KeyframeWithoutParameterSets)
    );
    assert!(matches!(
        read(b"\0\0\0\x01\x67\x64\0\0\0\x01\x68\x01"),
        Err(EncodedVideoRefusal::SequenceParameterSetDoesNotRead(_))
    ));
}
