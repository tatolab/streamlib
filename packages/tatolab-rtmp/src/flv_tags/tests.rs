// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// 1920x1080, coded as 1920x1088 and cropped, as x264 writes it.
pub const SPS_1080P: &[u8] = &[
    0x67, 0xf4, 0x00, 0x28, 0x91, 0x96, 0x40, 0x1e, 0x00, 0x89, 0xf8, 0x9c, 0x04, 0x40, 0x00, 0x00,
    0x03, 0x00, 0x40, 0x00, 0x00, 0x0c, 0x83, 0xc6, 0x0c, 0x92,
];
pub const PPS: &[u8] = &[0x68, 0xeb, 0xc3, 0xc4, 0x48, 0x44];

pub fn a_keyframe() -> Vec<u8> {
    [
        &[0, 0, 0, 1, 0x09, 0x10, 0, 0, 0, 1],
        SPS_1080P,
        &[0, 0, 0, 1],
        PPS,
        &[0, 0, 1, 0x65, 0x88, 0x84, 0x21],
    ]
    .concat()
}

#[test]
fn a_keyframes_parameter_sets_become_the_configuration_a_server_takes() {
    let parameter_sets = H264ParameterSets::read_from_keyframe(&a_keyframe()).expect("reads");
    assert_eq!(parameter_sets.picture_size(), Ok((1920, 1080)));

    let expected = [
        &[
            0x17,
            0,
            0,
            0,
            0,
            1,
            0xf4,
            0x00,
            0x28,
            0xFF,
            0xE1,
            0,
            SPS_1080P.len() as u8,
        ][..],
        SPS_1080P,
        &[1, 0, PPS.len() as u8],
        PPS,
    ]
    .concat();
    assert_eq!(parameter_sets.to_configuration_tag(), expected);
}

#[test]
fn a_picture_carries_lengths_for_start_codes_and_no_parameter_sets() {
    assert_eq!(
        video_tag(&a_keyframe(), true).expect("a tag")[..],
        [0x17, 1, 0, 0, 0, 0, 0, 0, 4, 0x65, 0x88, 0x84, 0x21]
    );
    assert_eq!(
        video_tag(&[0, 0, 1, 0x41, 7, 0, 0, 0, 1, 0x41, 8], false).expect("a tag")[..],
        [0x27, 1, 0, 0, 0, 0, 0, 0, 2, 0x41, 7, 0, 0, 0, 2, 0x41, 8]
    );
}

#[test]
fn an_access_unit_flv_cannot_carry_is_refused() {
    assert_eq!(
        video_tag(&[0, 0, 0, 4, 0x65, 1, 2, 3], true),
        Err(FlvTagRefusal::NotAnnexB)
    );
    assert_eq!(
        H264ParameterSets::read_from_keyframe(&[0, 0, 1, 0x65, 0x88]),
        Err(FlvTagRefusal::KeyframeWithoutParameterSets)
    );
}

#[test]
fn sound_and_its_configuration_carry_the_aac_header() {
    assert_eq!(
        audio_configuration_tag(&[0x11, 0x90])[..],
        [0xAF, 0, 0x11, 0x90]
    );
    assert_eq!(audio_tag(&[1, 2, 3])[..], [0xAF, 1, 1, 2, 3]);
}
