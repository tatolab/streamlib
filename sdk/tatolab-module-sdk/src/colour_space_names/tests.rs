// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::module_host_payload_descriptor::MODULE_HOST_NO_COLOUR_SPACE;

#[test]
fn every_id_names_one_colour_space_and_none_is_zero() {
    for (index, space) in COLOUR_SPACE_NAMES.iter().enumerate() {
        assert_eq!(usize::from(space.id), index + 1, "{}", space.name);
        assert_eq!(colour_space_of_name(space.name), Some(space));
        assert_eq!(colour_space_of_id(space.id), Some(space));
    }
    assert_eq!(colour_space_of_id(0), None);
    assert_eq!(colour_space_of_id(u16::MAX), None);
    assert_eq!(AN_8_BIT_PICTURE_S_COLOUR_SPACE.name, "sRGB - Display");
}

/// Fail-without-fix: renumber the table and every frame written before reads as another space.
#[test]
fn the_ids_of_the_names_frames_already_carry_never_change() {
    let id = |name: &str| colour_space_of_name(name).unwrap().id;
    assert_eq!(id("sRGB - Display"), 1);
    assert_eq!(id("ACEScg"), 13);
    assert_eq!(id("Linear Rec.709 (sRGB)"), 56);
    assert_eq!(id("S-Log3 S-Gamut3.Cine"), 37);
    assert_eq!(id("CIE XYZ-D65 - Scene-referred"), 59);
}

/// Every colour space of OCIO's ACES studio config v5.0.0, as PyOpenColorIO 2.6 lists it.
///
/// Fail-without-fix: leave one out, or add one the config lacks, and the counts differ.
#[test]
fn the_table_holds_every_colour_space_of_the_studio_config() {
    assert_eq!(COLOUR_SPACE_NAMES.len(), 59);
    assert_eq!(
        colour_space_of_name("Display P3 HDR - Display")
            .unwrap()
            .encoding,
        ColourSpaceEncoding::EdrVideo
    );
}

/// OCIO's aliases and the names MaterialX documents use resolve to the name in the table, as
/// OCIO resolves them, whatever their case.
///
/// Fail-without-fix: match names alone and each of these is refused.
#[test]
fn ocios_aliases_and_materialxs_names_resolve_to_the_name_in_the_table() {
    for (alias, name) in [
        ("acescg", "ACEScg"),
        ("lin_ap1", "ACEScg"),
        ("lin_rec709", "Linear Rec.709 (sRGB)"),
        ("lin_srgb", "Linear Rec.709 (sRGB)"),
        ("srgb_texture", "sRGB Encoded Rec.709 (sRGB)"),
        ("sRGB - Texture", "sRGB Encoded Rec.709 (sRGB)"),
        ("g22_rec709", "Gamma 2.2 Encoded Rec.709"),
        ("g18_rec709", "Gamma 1.8 Encoded Rec.709"),
        ("rec709_display", "Gamma 2.4 Encoded Rec.709"),
        ("lin_adobergb", "Linear AdobeRGB"),
        ("adobergb", "Gamma 2.2 Encoded AdobeRGB"),
        ("lin_displayp3", "Linear P3-D65"),
        ("srgb_displayp3", "sRGB Encoded P3-D65"),
        ("SRGB - DISPLAY", "sRGB - Display"),
    ] {
        assert_eq!(
            colour_space_of_name(alias).map(|space| space.name),
            Some(name),
            "{alias}"
        );
    }
}

#[test]
fn a_name_the_table_lacks_is_refused_listing_the_names_it_has() {
    assert_eq!(colour_space_of_name("Linear sRGB"), None);
    let refused = refusal_of_a_colour_space_the_table_lacks("Linear sRGB");
    assert!(
        refused.contains("\"Linear sRGB\" is not a colour space"),
        "{refused}"
    );
    assert!(refused.contains("ACEScg"), "{refused}");
    assert!(colour_space_of_name("ACEScg").unwrap().is_linear());
    assert!(!colour_space_of_name("sRGB - Display").unwrap().is_linear());
    assert!(
        !colour_space_of_name("S-Log3 S-Gamut3.Cine")
            .unwrap()
            .is_linear()
    );
}

#[test]
fn an_8_bit_display_input_refuses_a_float_picture_a_linear_one_and_one_the_table_lacks() {
    use crate::ModuleHostImageFrame;

    let format =
        |wire_name: &str| ModuleHostImageFrame::texture_format_of_the_wire_name(wire_name).unwrap();
    let refused = |texture_format: u32, space: u16| {
        refusal_of_a_picture_an_8_bit_display_input_cannot_read("video", texture_format, space)
    };
    let rgba8 = format("rgba8_unorm");
    assert_eq!(
        refused(rgba8, 0),
        None,
        "a picture naming none reads as sRGB"
    );
    assert_eq!(refused(rgba8, 1), None);
    assert!(
        refused(format("rgba16_float"), 56)
            .unwrap()
            .contains("a frame arrived a rgba16_float picture")
    );
    assert!(
        refused(999, 1)
            .unwrap()
            .contains("a picture of texture format 999, which this runtime does not know")
    );
    assert!(
        refused(rgba8, 13)
            .unwrap()
            .contains("arrived in \"ACEScg\", a linear colour space")
    );
    let unknown = refused(rgba8, 999).unwrap();
    assert!(
        unknown.starts_with("input port \"video\" takes 8-bit display pictures"),
        "{unknown}"
    );
    assert!(
        unknown.contains("colour space 999, which this runtime's table of colour spaces lacks")
    );
}

#[test]
fn a_nodes_setting_names_a_colour_space_by_name_or_alias_or_none_and_refuses_one_unknown() {
    let s_log3 = colour_space_of_name("S-Log3 S-Gamut3.Cine");
    assert_eq!(colour_space_named(Some("S-Log3 S-Gamut3.Cine")), Ok(s_log3));
    assert_eq!(
        colour_space_named(Some(" acescg ")),
        Ok(colour_space_of_name("ACEScg"))
    );
    assert_eq!(colour_space_named(None), Ok(None));
    assert_eq!(colour_space_named(Some("  ")), Ok(None));
    assert_eq!(
        colour_space_named(Some("Not a space")),
        Err(refusal_of_a_colour_space_the_table_lacks("Not a space"))
    );
}

#[test]
fn a_frame_carries_its_colour_spaces_id_or_the_id_naming_none() {
    let s_log3 = colour_space_of_name("S-Log3 S-Gamut3.Cine").unwrap();
    assert_eq!(colour_space_id_of(Some(s_log3)), s_log3.id);
    assert_eq!(colour_space_id_of(None), MODULE_HOST_NO_COLOUR_SPACE);
}
