// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The colour spaces a picture can name, each by the id its frame carries.
//!
//! The names are the colour spaces of OCIO's ACES studio config
//! (`studio-config-v5.0.0_aces-v2.1_ocio-v2.6`), spelled as that config spells
//! them. A frame carries the id beside its H.273 code points; id 0 names none.
//! Ids are never reused or renumbered: a new name is appended with the next id.

/// How a colour space encodes light, as OCIO's `encoding` attribute names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColourSpaceEncoding {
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
    /// Values that are not colour.
    Data,
}

/// One colour space a picture can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColourSpaceName {
    /// The id a frame carries.
    pub id: u16,
    /// Its name, as OCIO's ACES studio config spells it.
    pub name: &'static str,
    /// How it encodes light.
    pub encoding: ColourSpaceEncoding,
}

impl ColourSpaceName {
    /// Whether its values are in proportion to light, which a node that takes display colour
    /// cannot read as it reads display colour.
    pub fn is_linear(&self) -> bool {
        matches!(
            self.encoding,
            ColourSpaceEncoding::SceneLinear | ColourSpaceEncoding::DisplayLinear
        )
    }
}

/// The colour space of an 8-bit RGB picture that names none: display-referred sRGB.
pub const AN_8_BIT_PICTURE_S_COLOUR_SPACE: &ColourSpaceName = &COLOUR_SPACE_NAMES[0];

/// Every colour space a picture can name, by id.
pub const COLOUR_SPACE_NAMES: &[ColourSpaceName] = &[
    ColourSpaceName {
        id: 1,
        name: "sRGB - Display",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 2,
        name: "Gamma 2.2 Rec.709 - Display",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 3,
        name: "Display P3 - Display",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 4,
        name: "Display P3 HDR - Display",
        encoding: ColourSpaceEncoding::EdrVideo,
    },
    ColourSpaceName {
        id: 5,
        name: "Gamma 2.6 P3-D65 - Display",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 6,
        name: "Rec.1886 Rec.709 - Display",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 7,
        name: "Rec.2100-HLG - Display",
        encoding: ColourSpaceEncoding::HdrVideo,
    },
    ColourSpaceName {
        id: 8,
        name: "Rec.2100-PQ - Display",
        encoding: ColourSpaceEncoding::HdrVideo,
    },
    ColourSpaceName {
        id: 9,
        name: "ST2084-P3-D65 - Display",
        encoding: ColourSpaceEncoding::HdrVideo,
    },
    ColourSpaceName {
        id: 10,
        name: "ACES2065-1",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 11,
        name: "ACEScc",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 12,
        name: "ACEScct",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 13,
        name: "ACEScg",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 14,
        name: "ADX10",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 15,
        name: "ADX16",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 16,
        name: "Apple Log",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 17,
        name: "Apple Log 2",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 18,
        name: "Linear Apple Wide Gamut",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 19,
        name: "ARRI LogC3 (EI800)",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 20,
        name: "Linear ARRI Wide Gamut 3",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 21,
        name: "ARRI LogC4",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 22,
        name: "Linear ARRI Wide Gamut 4",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 23,
        name: "BMDFilm WideGamut Gen5",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 24,
        name: "Linear BMD WideGamut Gen5",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 25,
        name: "DaVinci Intermediate WideGamut",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 26,
        name: "Linear DaVinci WideGamut",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 27,
        name: "CanonLog2 CinemaGamut D55",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 28,
        name: "Linear CinemaGamut D55",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 29,
        name: "CanonLog3 CinemaGamut D55",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 30,
        name: "D-Log D-Gamut",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 31,
        name: "Linear D-Gamut",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 32,
        name: "V-Log V-Gamut",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 33,
        name: "Linear V-Gamut",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 34,
        name: "Log3G10 REDWideGamutRGB",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 35,
        name: "Linear REDWideGamutRGB",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 36,
        name: "S-Log3 S-Gamut3",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 37,
        name: "S-Log3 S-Gamut3.Cine",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 38,
        name: "S-Log3 Venice S-Gamut3",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 39,
        name: "S-Log3 Venice S-Gamut3.Cine",
        encoding: ColourSpaceEncoding::Log,
    },
    ColourSpaceName {
        id: 40,
        name: "Linear S-Gamut3",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 41,
        name: "Linear S-Gamut3.Cine",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 42,
        name: "Linear Venice S-Gamut3",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 43,
        name: "Linear Venice S-Gamut3.Cine",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 44,
        name: "sRGB Encoded Rec.709 (sRGB)",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 45,
        name: "Gamma 1.8 Encoded Rec.709",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 46,
        name: "Gamma 2.2 Encoded Rec.709",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 47,
        name: "Gamma 2.4 Encoded Rec.709",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 48,
        name: "Camera Rec.709",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 49,
        name: "sRGB Encoded P3-D65",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 50,
        name: "Gamma 2.2 Encoded AdobeRGB",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 51,
        name: "sRGB Encoded AP1",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 52,
        name: "Gamma 2.2 Encoded AP1",
        encoding: ColourSpaceEncoding::SdrVideo,
    },
    ColourSpaceName {
        id: 53,
        name: "Linear AdobeRGB",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 54,
        name: "Linear P3-D65",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 55,
        name: "Linear Rec.2020",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 56,
        name: "Linear Rec.709 (sRGB)",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
    ColourSpaceName {
        id: 57,
        name: "Raw",
        encoding: ColourSpaceEncoding::Data,
    },
    ColourSpaceName {
        id: 58,
        name: "CIE XYZ-D65 - Display-referred",
        encoding: ColourSpaceEncoding::DisplayLinear,
    },
    ColourSpaceName {
        id: 59,
        name: "CIE XYZ-D65 - Scene-referred",
        encoding: ColourSpaceEncoding::SceneLinear,
    },
];

/// The colour space a frame's `id` names; `None` for 0, which names none, or an id no name has.
pub fn colour_space_of_id(id: u16) -> Option<&'static ColourSpaceName> {
    COLOUR_SPACE_NAMES.get(usize::from(id).checked_sub(1)?)
}

/// The colour space `name` names, refused for a name the table lacks, listing the ones it has.
pub fn colour_space_named(name: &str) -> crate::core::Result<&'static ColourSpaceName> {
    COLOUR_SPACE_NAMES
        .iter()
        .find(|space| space.name == name)
        .ok_or_else(|| {
            let names: Vec<&str> = COLOUR_SPACE_NAMES.iter().map(|space| space.name).collect();
            crate::core::Error::Configuration(format!(
                "{name:?} is not a colour space a picture can name; the colour spaces are those \
                 of OCIO's ACES studio config: {}",
                names.join(", ")
            ))
        })
}

#[cfg(test)]
mod tests;
