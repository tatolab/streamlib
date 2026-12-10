// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn every_id_names_one_colour_space_and_none_is_zero() {
    for (index, space) in COLOUR_SPACE_NAMES.iter().enumerate() {
        assert_eq!(usize::from(space.id), index + 1, "{}", space.name);
        assert_eq!(colour_space_named(space.name).unwrap(), space);
        assert_eq!(colour_space_of_id(space.id), Some(space));
    }
    assert_eq!(colour_space_of_id(0), None);
    assert_eq!(colour_space_of_id(u16::MAX), None);
    assert_eq!(AN_8_BIT_PICTURE_S_COLOUR_SPACE.name, "sRGB - Display");
}

/// Fail-without-fix: renumber the table and every frame written before reads as another space.
#[test]
fn the_ids_of_the_names_frames_already_carry_never_change() {
    assert_eq!(colour_space_named("sRGB - Display").unwrap().id, 1);
    assert_eq!(colour_space_named("ACEScg").unwrap().id, 13);
    assert_eq!(colour_space_named("Linear Rec.709 (sRGB)").unwrap().id, 56);
    assert_eq!(colour_space_named("S-Log3 S-Gamut3.Cine").unwrap().id, 37);
    assert_eq!(
        colour_space_named("CIE XYZ-D65 - Scene-referred")
            .unwrap()
            .id,
        59
    );
}

/// Every colour space of OCIO's ACES studio config v5.0.0, as PyOpenColorIO 2.6 lists it.
///
/// Fail-without-fix: leave one out, or add one the config lacks, and the counts differ.
#[test]
fn the_table_holds_every_colour_space_of_the_studio_config() {
    assert_eq!(COLOUR_SPACE_NAMES.len(), 59);
    assert_eq!(
        colour_space_named("Display P3 HDR - Display")
            .unwrap()
            .encoding,
        ColourSpaceEncoding::EdrVideo
    );
}

#[test]
fn a_name_the_table_lacks_is_refused_listing_the_names_it_has() {
    let refused = colour_space_named("Linear sRGB").unwrap_err().to_string();
    assert!(
        refused.contains("\"Linear sRGB\" is not a colour space"),
        "{refused}"
    );
    assert!(refused.contains("ACEScg"), "{refused}");
    assert!(colour_space_named("ACEScg").unwrap().is_linear());
    assert!(!colour_space_named("sRGB - Display").unwrap().is_linear());
    assert!(
        !colour_space_named("S-Log3 S-Gamut3.Cine")
            .unwrap()
            .is_linear()
    );
}
