// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use mp4_atom::{Codec, Colr};

use super::*;
use crate::encoded_test_source::encoded_test_source;

const BT709_LIMITED_RANGE: Colr = Colr::Nclx {
    colour_primaries: 1,
    transfer_characteristics: 1,
    matrix_coefficients: 1,
    full_range_flag: false,
};

fn description_of_the_test_source(codec: VideoCodec) -> VideoTrackDescription {
    let keyframe = &encoded_test_source(codec, 0)[0].access_unit;
    VideoTrackDescription::read_from_keyframe(codec, keyframe).unwrap()
}

#[test]
fn an_h264_track_states_its_size_its_color_and_its_parameter_sets() {
    let description = description_of_the_test_source(VideoCodec::H264);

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
}

#[test]
fn an_h265_track_states_its_size_its_color_and_its_profile() {
    let description = description_of_the_test_source(VideoCodec::H265);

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
fn a_sample_holds_each_picture_nal_unit_after_its_length_and_no_parameter_sets() {
    let access_unit = [
        &[0, 0, 0, 1, 0x09, 0xF0][..],
        &[0, 0, 0, 1, 0x67, 1, 2, 3],
        &[0, 0, 0, 1, 0x68, 4],
        &[0, 0, 1, 0x65, 0, 0, 3, 1, 7, 0, 0],
        &[0, 0, 1, 0x65, 8],
    ]
    .concat();

    assert_eq!(
        picture_sample(VideoCodec::H264, &access_unit).unwrap(),
        [0, 0, 0, 6, 0x65, 0, 0, 3, 1, 7, 0, 0, 0, 2, 0x65, 8]
    );
}

#[test]
fn what_is_not_an_encoders_keyframe_is_refused_by_name() {
    let read = |bytes: &[u8]| VideoTrackDescription::read_from_keyframe(VideoCodec::H264, bytes);

    assert_eq!(read(b"\x65picture"), Err(EncodedVideoRefusal::NotAnnexB));
    assert_eq!(
        read(b"\0\0\0\x01\x65picture"),
        Err(EncodedVideoRefusal::KeyframeWithoutParameterSets)
    );
    assert!(matches!(
        read(b"\0\0\0\x01\x67\x64\0\0\0\x01\x68\x01"),
        Err(EncodedVideoRefusal::SequenceParameterSetDoesNotRead(_))
    ));
}
