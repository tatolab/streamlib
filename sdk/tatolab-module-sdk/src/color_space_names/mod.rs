// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The color spaces a picture can name, each by the id its frame carries.
//!
//! The names are the color spaces of OCIO's ACES studio config
//! (`studio-config-v5.0.0_aces-v2.1_ocio-v2.6`), spelled as that config spells
//! them. A frame carries the id beside its H.273 code points; id 0 names none.
//! Ids are never reused or renumbered: a new name is appended with the next id.

/// How a color space encodes light, as OCIO's `encoding` attribute names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColorSpaceEncoding {
    /// Light in proportion to the scene's, such as ACEScg.
    SceneLinear,
    /// Light in proportion to what a display emits.
    DisplayLinear,
    /// A camera's or a grading space's logarithmic curve, such as S-Log3.
    Log,
    /// Display-referred standard dynamic range video, such as sRGB.
    SdrVideo,
    /// Display-referred high dynamic range video, such as Rec.2100-PQ.
    HdrVideo,
    /// Display-referred extended dynamic range video, such as Display P3 HDR.
    EdrVideo,
    /// Values that are not color.
    Data,
}

/// One color space a picture can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorSpaceName {
    /// The id a frame carries.
    pub id: u16,
    /// Its name, as OCIO's ACES studio config spells it.
    pub name: &'static str,

    /// How it encodes light.
    pub encoding: ColorSpaceEncoding,
    /// The other names OCIO's ACES studio config knows it by, such as `lin_rec709`, and those
    /// MaterialX documents name it by.
    pub aliases: &'static [&'static str],
}

impl ColorSpaceName {
    /// Whether its values are in proportion to light, which a node that takes display color
    /// cannot read as it reads display color.
    pub fn is_linear(&self) -> bool {
        matches!(
            self.encoding,
            ColorSpaceEncoding::SceneLinear | ColorSpaceEncoding::DisplayLinear
        )
    }
}

/// The color space of an 8-bit RGB picture that names none: display-referred sRGB.
pub const AN_8_BIT_PICTURE_S_COLOR_SPACE: &ColorSpaceName = &COLOR_SPACE_NAMES[0];

/// Every color space a picture can name, by id.
pub const COLOR_SPACE_NAMES: &[ColorSpaceName] = &[
    ColorSpaceName {
        id: 1,
        name: "sRGB - Display",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &["srgb_display", "srgb_rec709_display"],
    },
    ColorSpaceName {
        id: 2,
        name: "Gamma 2.2 Rec.709 - Display",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &["g22_rec709_display"],
    },
    ColorSpaceName {
        id: 3,
        name: "Display P3 - Display",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &["displayp3_display", "srgb_p3d65_display"],
    },
    ColorSpaceName {
        id: 4,
        name: "Display P3 HDR - Display",
        encoding: ColorSpaceEncoding::EdrVideo,
        aliases: &["displayp3_hdr_display", "srgbe_p3d65_display"],
    },
    ColorSpaceName {
        id: 5,
        name: "Gamma 2.6 P3-D65 - Display",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &["g26_p3d65_display", "P3-D65 - Display", "p3d65_display"],
    },
    ColorSpaceName {
        id: 6,
        name: "Rec.1886 Rec.709 - Display",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &["rec1886_rec709_display", "g24_rec709_display"],
    },
    ColorSpaceName {
        id: 7,
        name: "Rec.2100-HLG - Display",
        encoding: ColorSpaceEncoding::HdrVideo,
        aliases: &["rec2100_hlg_display", "hlg_rec2020_display"],
    },
    ColorSpaceName {
        id: 8,
        name: "Rec.2100-PQ - Display",
        encoding: ColorSpaceEncoding::HdrVideo,
        aliases: &["rec2100_pq_display", "pq_rec2020_display"],
    },
    ColorSpaceName {
        id: 9,
        name: "ST2084-P3-D65 - Display",
        encoding: ColorSpaceEncoding::HdrVideo,
        aliases: &["st2084_p3d65_display", "pq_p3d65_display"],
    },
    ColorSpaceName {
        id: 10,
        name: "ACES2065-1",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "aces2065_1",
            "aces",
            "ACES - ACES2065-1",
            "lin_ap0",
            "lin_ap0_scene",
        ],
    },
    ColorSpaceName {
        id: 11,
        name: "ACEScc",
        encoding: ColorSpaceEncoding::Log,
        aliases: &["ACES - ACEScc", "acescc_ap1", "ocio:acescc_ap1_scene"],
    },
    ColorSpaceName {
        id: 12,
        name: "ACEScct",
        encoding: ColorSpaceEncoding::Log,
        aliases: &["ACES - ACEScct", "acescct_ap1", "ocio:acescct_ap1_scene"],
    },
    ColorSpaceName {
        id: 13,
        name: "ACEScg",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &["ACES - ACEScg", "lin_ap1", "lin_ap1_scene"],
    },
    ColorSpaceName {
        id: 14,
        name: "ADX10",
        encoding: ColorSpaceEncoding::Log,
        aliases: &["Input - ADX - ADX10", "ocio:adx10_apd_scene"],
    },
    ColorSpaceName {
        id: 15,
        name: "ADX16",
        encoding: ColorSpaceEncoding::Log,
        aliases: &["Input - ADX - ADX16", "ocio:adx16_apd_scene"],
    },
    ColorSpaceName {
        id: 16,
        name: "Apple Log",
        encoding: ColorSpaceEncoding::Log,
        aliases: &["apple_log", "ocio:applelog_rec2020_scene"],
    },
    ColorSpaceName {
        id: 17,
        name: "Apple Log 2",
        encoding: ColorSpaceEncoding::Log,
        aliases: &["apple_log_2", "ocio:applelog_applewg_scene"],
    },
    ColorSpaceName {
        id: 18,
        name: "Linear Apple Wide Gamut",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &["lin_apple_wide_gamut", "ocio:lin_applewg_scene"],
    },
    ColorSpaceName {
        id: 19,
        name: "ARRI LogC3 (EI800)",
        encoding: ColorSpaceEncoding::Log,
        aliases: &[
            "arri_logc3_ei800",
            "logc3ei800_alexawide",
            "Input - ARRI - V3 LogC (EI800) - Wide Gamut",
            "ocio:arrilogc3_awg3_scene",
        ],
    },
    ColorSpaceName {
        id: 20,
        name: "Linear ARRI Wide Gamut 3",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_arri_wide_gamut_3",
            "lin_alexawide",
            "Input - ARRI - Linear - ALEXA Wide Gamut",
            "ocio:lin_awg3_scene",
        ],
    },
    ColorSpaceName {
        id: 21,
        name: "ARRI LogC4",
        encoding: ColorSpaceEncoding::Log,
        aliases: &["arri_logc4", "ocio:arrilogc4_awg4_scene"],
    },
    ColorSpaceName {
        id: 22,
        name: "Linear ARRI Wide Gamut 4",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &["lin_arri_wide_gamut_4", "lin_awg4", "ocio:lin_awg4_scene"],
    },
    ColorSpaceName {
        id: 23,
        name: "BMDFilm WideGamut Gen5",
        encoding: ColorSpaceEncoding::Log,
        aliases: &["bmdfilm_widegamut_gen5", "ocio:bmdfilm5_wg5_scene"],
    },
    ColorSpaceName {
        id: 24,
        name: "Linear BMD WideGamut Gen5",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &["lin_bmd_widegamut_gen5", "ocio:lin_bmdwg5_scene"],
    },
    ColorSpaceName {
        id: 25,
        name: "DaVinci Intermediate WideGamut",
        encoding: ColorSpaceEncoding::Log,
        aliases: &["davinci_intermediate_widegamut", "ocio:davinci_dwg_scene"],
    },
    ColorSpaceName {
        id: 26,
        name: "Linear DaVinci WideGamut",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &["lin_davinci_widegamut", "ocio:lin_dwg_scene"],
    },
    ColorSpaceName {
        id: 27,
        name: "CanonLog2 CinemaGamut D55",
        encoding: ColorSpaceEncoding::Log,
        aliases: &[
            "canonlog2_cinemagamut_d55",
            "canonlog2_cgamutday",
            "Input - Canon - Canon-Log2 - Cinema Gamut Daylight",
            "ocio:canonlog2_cgamutd55_scene",
        ],
    },
    ColorSpaceName {
        id: 28,
        name: "Linear CinemaGamut D55",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_cinemagamut_d55",
            "lin_canoncgamutday",
            "Input - Canon - Linear - Canon Cinema Gamut Daylight",
            "ocio:lin_cgamutd55_scene",
        ],
    },
    ColorSpaceName {
        id: 29,
        name: "CanonLog3 CinemaGamut D55",
        encoding: ColorSpaceEncoding::Log,
        aliases: &[
            "canonlog3_cinemagamut_d55",
            "canonlog3_cgamutday",
            "Input - Canon - Canon-Log3 - Cinema Gamut Daylight",
            "ocio:canonlog3_cgamutd55_scene",
        ],
    },
    ColorSpaceName {
        id: 30,
        name: "D-Log D-Gamut",
        encoding: ColorSpaceEncoding::Log,
        aliases: &["dlog_dgamut", "ocio:djilog_dgamut_scene"],
    },
    ColorSpaceName {
        id: 31,
        name: "Linear D-Gamut",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &["lin_dgamut", "ocio:lin_dgamut_scene"],
    },
    ColorSpaceName {
        id: 32,
        name: "V-Log V-Gamut",
        encoding: ColorSpaceEncoding::Log,
        aliases: &[
            "vlog_vgamut",
            "Input - Panasonic - V-Log - V-Gamut",
            "ocio:vlog_vgamut_scene",
        ],
    },
    ColorSpaceName {
        id: 33,
        name: "Linear V-Gamut",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_vgamut",
            "Input - Panasonic - Linear - V-Gamut",
            "ocio:lin_vgamut_scene",
        ],
    },
    ColorSpaceName {
        id: 34,
        name: "Log3G10 REDWideGamutRGB",
        encoding: ColorSpaceEncoding::Log,
        aliases: &[
            "log3g10_redwidegamutrgb",
            "rl3g10_rwg",
            "Input - RED - REDLog3G10 - REDWideGamutRGB",
            "ocio:redlog3g10_rwg_scene",
        ],
    },
    ColorSpaceName {
        id: 35,
        name: "Linear REDWideGamutRGB",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_redwidegamutrgb",
            "lin_rwg",
            "Input - RED - Linear - REDWideGamutRGB",
            "ocio:lin_rwg_scene",
        ],
    },
    ColorSpaceName {
        id: 36,
        name: "S-Log3 S-Gamut3",
        encoding: ColorSpaceEncoding::Log,
        aliases: &[
            "slog3_sgamut3",
            "Input - Sony - S-Log3 - S-Gamut3",
            "ocio:slog3_sgamut3_scene",
        ],
    },
    ColorSpaceName {
        id: 37,
        name: "S-Log3 S-Gamut3.Cine",
        encoding: ColorSpaceEncoding::Log,
        aliases: &[
            "slog3_sgamut3cine",
            "slog3_sgamutcine",
            "Input - Sony - S-Log3 - S-Gamut3.Cine",
            "ocio:slog3_sgamut3cine_scene",
        ],
    },
    ColorSpaceName {
        id: 38,
        name: "S-Log3 Venice S-Gamut3",
        encoding: ColorSpaceEncoding::Log,
        aliases: &[
            "slog3_venice_sgamut3",
            "Input - Sony - S-Log3 - Venice S-Gamut3",
            "ocio:slog3_sgamut3venice_scene",
        ],
    },
    ColorSpaceName {
        id: 39,
        name: "S-Log3 Venice S-Gamut3.Cine",
        encoding: ColorSpaceEncoding::Log,
        aliases: &[
            "slog3_venice_sgamut3cine",
            "slog3_venice_sgamutcine",
            "Input - Sony - S-Log3 - Venice S-Gamut3.Cine",
            "ocio:slog3_sgamut3cinevenice_scene",
        ],
    },
    ColorSpaceName {
        id: 40,
        name: "Linear S-Gamut3",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_sgamut3",
            "Input - Sony - Linear - S-Gamut3",
            "ocio:lin_sgamut3_scene",
        ],
    },
    ColorSpaceName {
        id: 41,
        name: "Linear S-Gamut3.Cine",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_sgamut3cine",
            "Input - Sony - Linear - S-Gamut3.Cine",
            "ocio:lin_sgamut3cine_scene",
        ],
    },
    ColorSpaceName {
        id: 42,
        name: "Linear Venice S-Gamut3",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_venice_sgamut3",
            "Input - Sony - Linear - Venice S-Gamut3",
            "ocio:lin_sgamut3venice_scene",
        ],
    },
    ColorSpaceName {
        id: 43,
        name: "Linear Venice S-Gamut3.Cine",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_venice_sgamut3cine",
            "Input - Sony - Linear - Venice S-Gamut3.Cine",
            "ocio:lin_sgamut3cinevenice_scene",
        ],
    },
    ColorSpaceName {
        id: 44,
        name: "sRGB Encoded Rec.709 (sRGB)",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &[
            "srgb_encoded_rec709_srgb",
            "srgb_texture",
            "srgb_rec709_scene",
            "Utility - sRGB - Texture",
            "Input - Generic - sRGB - Texture",
            "sRGB - Texture",
            "srgb_tx",
        ],
    },
    ColorSpaceName {
        id: 45,
        name: "Gamma 1.8 Encoded Rec.709",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &[
            "g18_encoded_rec709",
            "g18_rec709",
            "Utility - Gamma 1.8 - Rec.709 - Texture",
            "Gamma 1.8 Rec.709 - Texture",
            "g18_rec709_tx",
            "g18_rec709_scene",
        ],
    },
    ColorSpaceName {
        id: 46,
        name: "Gamma 2.2 Encoded Rec.709",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &[
            "g22_encoded_rec709",
            "g22_rec709",
            "Utility - Gamma 2.2 - Rec.709 - Texture",
            "Gamma 2.2 Rec.709 - Texture",
            "g22_rec709_tx",
            "g22_rec709_scene",
        ],
    },
    ColorSpaceName {
        id: 47,
        name: "Gamma 2.4 Encoded Rec.709",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &[
            "g24_encoded_rec709",
            "g24_rec709",
            "rec709_display",
            "Utility - Rec.709 - Display",
            "Gamma 2.4 Rec.709 - Texture",
            "g24_rec709_tx",
            "ocio:g24_rec709_scene",
            "g24_rec709_scene",
        ],
    },
    ColorSpaceName {
        id: 48,
        name: "Camera Rec.709",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &[
            "camera_rec709",
            "rec709_camera",
            "Utility - Rec.709 - Camera",
            "ocio:itu709_rec709_scene",
        ],
    },
    ColorSpaceName {
        id: 49,
        name: "sRGB Encoded P3-D65",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &[
            "srgb_encoded_p3d65",
            "srgb_p3d65",
            "srgb_displayp3",
            "srgb_p3d65_scene",
            "sRGB Encoded P3-D65 - Texture",
            "srgb_encoded_p3d65_tx",
        ],
    },
    ColorSpaceName {
        id: 50,
        name: "Gamma 2.2 Encoded AdobeRGB",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &["g22_encoded_adobergb", "adobergb", "g22_adobergb_scene"],
    },
    ColorSpaceName {
        id: 51,
        name: "sRGB Encoded AP1",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &[
            "srgb_encoded_ap1",
            "srgb_ap1",
            "srgb_ap1_scene",
            "sRGB Encoded AP1 - Texture",
            "srgb_encoded_ap1_tx",
        ],
    },
    ColorSpaceName {
        id: 52,
        name: "Gamma 2.2 Encoded AP1",
        encoding: ColorSpaceEncoding::SdrVideo,
        aliases: &[
            "g22_encoded_ap1",
            "g22_ap1",
            "Gamma 2.2 AP1 - Texture",
            "g22_ap1_tx",
            "g22_ap1_scene",
        ],
    },
    ColorSpaceName {
        id: 53,
        name: "Linear AdobeRGB",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_adobergb",
            "lin_adobergb_scene",
            "Utility - Linear - Adobe RGB",
        ],
    },
    ColorSpaceName {
        id: 54,
        name: "Linear P3-D65",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_p3d65",
            "lin_displayp3",
            "lin_p3d65_scene",
            "Utility - Linear - P3-D65",
            "Linear Display P3",
        ],
    },
    ColorSpaceName {
        id: 55,
        name: "Linear Rec.2020",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_rec2020",
            "lin_rec2020_scene",
            "Utility - Linear - Rec.2020",
        ],
    },
    ColorSpaceName {
        id: 56,
        name: "Linear Rec.709 (sRGB)",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &[
            "lin_rec709_srgb",
            "lin_rec709",
            "lin_rec709_scene",
            "lin_srgb",
            "Utility - Linear - sRGB",
            "Utility - Linear - Rec.709",
        ],
    },
    ColorSpaceName {
        id: 57,
        name: "Raw",
        encoding: ColorSpaceEncoding::Data,
        aliases: &["Utility - Raw", "none"],
    },
    ColorSpaceName {
        id: 58,
        name: "CIE XYZ-D65 - Display-referred",
        encoding: ColorSpaceEncoding::DisplayLinear,
        aliases: &[
            "cie_xyz_d65_display",
            "lin_ciexyzd65_display",
            "ocio:lin_ciexyzd65_display",
        ],
    },
    ColorSpaceName {
        id: 59,
        name: "CIE XYZ-D65 - Scene-referred",
        encoding: ColorSpaceEncoding::SceneLinear,
        aliases: &["cie_xyz_d65_scene", "lin_ciexyzd65_scene"],
    },
];

/// The color space a frame's `id` names; `None` for
/// [`crate::module_host_payload_descriptor::MODULE_HOST_NO_COLOR_SPACE`], which names none, or an
/// id no name has.
pub fn color_space_of_id(id: u16) -> Option<&'static ColorSpaceName> {
    COLOR_SPACE_NAMES.get(usize::from(id).checked_sub(1)?)
}

/// The color space a node's setting `name` names, as [`color_space_of_name`] finds it: `None`
/// for none or a blank name, and refused in [`refusal_of_a_color_space_the_table_lacks`]'s words
/// for a name the table lacks.
pub fn color_space_named(name: Option<&str>) -> Result<Option<&'static ColorSpaceName>, String> {
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        None => Ok(None),
        Some(name) => color_space_of_name(name)
            .map(Some)
            .ok_or_else(|| refusal_of_a_color_space_the_table_lacks(name)),
    }
}

/// [`color_space_named`] for a Python node's setting, a name the table lacks raised as a
/// `ValueError`.
#[cfg(feature = "pyo3")]
pub fn color_space_named_for_python(
    name: Option<&str>,
) -> pyo3::PyResult<Option<&'static ColorSpaceName>> {
    color_space_named(name).map_err(pyo3::exceptions::PyValueError::new_err)
}

/// The id a frame carries for `space`: [`crate::module_host_payload_descriptor::MODULE_HOST_NO_COLOR_SPACE`]
/// for none.
pub fn color_space_id_of(space: Option<&ColorSpaceName>) -> u16 {
    space.map_or(
        crate::module_host_payload_descriptor::MODULE_HOST_NO_COLOR_SPACE,
        |space| space.id,
    )
}

/// The color space `name` names: its name or one of its aliases, matched as OCIO matches them,
/// whatever their case; `None` for a name the table lacks.
pub fn color_space_of_name(name: &str) -> Option<&'static ColorSpaceName> {
    COLOR_SPACE_NAMES
        .iter()
        .find(|space| space.name.eq_ignore_ascii_case(name))
        .or_else(|| {
            COLOR_SPACE_NAMES.iter().find(|space| {
                space
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(name))
            })
        })
}

/// Why `name` is refused as a color space a picture can name, listing the ones it can.
pub fn refusal_of_a_color_space_the_table_lacks(name: &str) -> String {
    let names: Vec<&str> = COLOR_SPACE_NAMES.iter().map(|space| space.name).collect();
    format!(
        "{name:?} is not a color space a picture can name; the color spaces are those of \
         OCIO's ACES studio config: {}",
        names.join(", ")
    )
}

/// Why an input whose pixel formats are all 8-bit, on port `port_name`, refuses a picture of
/// the texture format `texture_format`, as an Image frame numbers it, in color space
/// `color_space_id`: a float picture, one in a linear color space, or one in a color space
/// this table lacks; `None` for an 8-bit display picture it reads. Every reader of an Image frame,
/// a Python node's input, a built-in's or a module's, refuses in these words.
#[must_use]
pub fn refusal_of_a_picture_an_8_bit_display_input_cannot_read(
    port_name: &str,
    texture_format: u32,
    color_space_id: u16,
) -> Option<String> {
    use crate::module_host_payload_descriptor::{MODULE_HOST_NO_COLOR_SPACE, ModuleHostImageFrame};

    let what = if ModuleHostImageFrame::texture_format_is_8_bit(texture_format) != Some(true) {
        match ModuleHostImageFrame::wire_name_of_the_texture_format(texture_format) {
            Some(wire_name) => format!("a {wire_name} picture"),
            None => format!(
                "a picture of texture format {texture_format}, which this runtime does not know"
            ),
        }
    } else if color_space_id == MODULE_HOST_NO_COLOR_SPACE {
        return None;
    } else {
        match color_space_of_id(color_space_id) {
            Some(space) if space.is_linear() => {
                format!("in {:?}, a linear color space", space.name)
            }
            Some(_) => return None,
            None => format!(
                "in color space {color_space_id}, which this runtime's table of color spaces lacks"
            ),
        }
    };
    Some(format!(
        "input port {port_name:?} takes 8-bit display pictures, and a frame arrived {what}. To \
         fix: convert it to an 8-bit display picture in front of this node, or declare pixel \
         formats on the port that take it"
    ))
}

#[cfg(test)]
mod tests;
