// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn an_hd_webcams_attributes_name_their_axes() {
    let color = MediaTypeColorAttributes {
        video_primaries: Some(2),
        transfer_function: Some(5),
        yuv_matrix: Some(2),
        nominal_range: Some(2),
    }
    .color_description();
    assert_eq!(color.primaries, Some("bt709"));
    assert_eq!(color.transfer, Some("bt709"));
    assert_eq!(color.matrix, Some("smpte170m"));
    assert_eq!(color.range, Some("limited"));
}

#[test]
fn wide_gamut_and_high_dynamic_range_attributes_name_their_axes() {
    let color = MediaTypeColorAttributes {
        video_primaries: Some(9),
        transfer_function: Some(15),
        yuv_matrix: Some(4),
        nominal_range: Some(1),
    }
    .color_description();
    assert_eq!(color.primaries, Some("bt2020"));
    assert_eq!(color.transfer, Some("smpte2084"));
    assert_eq!(color.matrix, Some("bt2020_ncl"));
    assert_eq!(color.range, Some("full"));
}

#[test]
fn an_absent_unknown_or_unheard_of_attribute_names_nothing() {
    for attribute in [None, Some(0), Some(99), Some(0x7fff_ffff)] {
        assert_eq!(
            MediaTypeColorAttributes {
                video_primaries: attribute,
                transfer_function: attribute,
                yuv_matrix: attribute,
                nominal_range: attribute,
            }
            .color_description(),
            CapturedFrameColorDescription::default(),
            "{attribute:?}"
        );
    }
}
