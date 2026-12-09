// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A `CameraCard` prim: a card a live video stands on inside the scene, cut out by a mask and
//! pushed into relief by a depth picture, which Scene Render is wired with, and matched to the
//! set by its exposure, white balance and tint.

use openusd::usd;

use super::{DrawnCard, bool_of, number_of, triple_of, world_transform};
use crate::scene_refusal::SceneRefusal;

/// How tall a card stands where it has no `height` authored, in scene units: a person's
/// height in metres.
const CARD_HEIGHT_DEFAULT: f32 = 1.7;

/// How far the nearest part of a card's depth picture comes toward its front where it has no
/// `relief` authored, in scene units.
const CARD_RELIEF_DEFAULT: f32 = 0.15;

/// The colour temperature a card's video is taken to be balanced for where it has no
/// `whiteBalance` authored, in kelvin: about D65's, which leaves the video as it arrives.
pub const WHITE_BALANCE_NEUTRAL: f32 = 6504.0;

/// The colour temperatures the Planckian locus fit below holds over, in kelvin.
const WHITE_BALANCE_RANGE: (f32, f32) = (1667.0, 25000.0);

/// The card `prim`: where it stands, how tall, how much relief its depth gives it, and whether
/// and how strongly it casts a shadow, with the defaults for what it leaves unauthored.
pub fn drawn_card(stage: &usd::Stage, prim: &usd::Prim) -> Result<DrawnCard, SceneRefusal> {
    let number = |name: &str| number_of(&prim.attribute(name)).map(|value| value as f32);
    Ok(DrawnCard {
        path: prim.path().to_string(),
        world: world_transform(stage, prim.path())?,
        height: number("height").unwrap_or(CARD_HEIGHT_DEFAULT).max(0.0),
        relief: number("relief").unwrap_or(CARD_RELIEF_DEFAULT),
        // A wire into a card that authors no `castShadow` drives it as a number.
        cast_shadow: bool_of(&prim.attribute("castShadow"))
            .or_else(|| number_of(&prim.attribute("castShadow")).map(|on| on >= 0.5))
            .unwrap_or(true),
        // A person keeps all of a light from what is behind them.
        shadow_strength: number("shadowStrength").unwrap_or(1.0).clamp(0.0, 1.0),
        video_gain: video_gain(
            number("exposure").unwrap_or(0.0),
            number("whiteBalance").unwrap_or(WHITE_BALANCE_NEUTRAL),
            // A wire into a card that authors no `tint` drives it as one number for all three.
            triple_of(&prim.attribute("tint"))
                .or_else(|| number_of(&prim.attribute("tint")).map(|gain| [gain; 3]))
                .map_or([1.0; 3], |tint| tint.map(|c| c as f32)),
        ),
    })
}

/// What a card's linear video is multiplied by: `exposure` stops brighter, balanced from light
/// of `kelvin` to D65's, as a photo editor's temperature does, so a lower temperature cools the
/// picture and a higher one warms it, and multiplied by `tint`. The balance keeps the picture's
/// luminance, so only `exposure` and `tint` brighten it.
pub fn video_gain(exposure: f32, kelvin: f32, tint: [f32; 3]) -> [f32; 3] {
    let neutral = planckian_linear_srgb(WHITE_BALANCE_NEUTRAL);
    let light = planckian_linear_srgb(kelvin);
    let balance: [f32; 3] =
        std::array::from_fn(|channel| neutral[channel] / light[channel].max(1e-6));
    let luminance = 0.2126 * balance[0] + 0.7152 * balance[1] + 0.0722 * balance[2];
    let brightness = exposure.clamp(-16.0, 16.0).exp2() / luminance.max(1e-6);
    std::array::from_fn(|channel| (balance[channel] * brightness * tint[channel]).max(0.0))
}

/// The colour of a black body at `kelvin`, in linear sRGB: its chromaticity on the Planckian
/// locus by Kim et al.'s cubic fit (2002), taken through CIE XYZ at a luminance of 1.
fn planckian_linear_srgb(kelvin: f32) -> [f32; 3] {
    let t = f64::from(kelvin.clamp(WHITE_BALANCE_RANGE.0, WHITE_BALANCE_RANGE.1));
    let (t2, t3) = (t * t, t * t * t);
    let x = if t <= 4000.0 {
        -0.2661239e9 / t3 - 0.2343589e6 / t2 + 0.8776956e3 / t + 0.179910
    } else {
        -3.0258469e9 / t3 + 2.1070379e6 / t2 + 0.2226347e3 / t + 0.240390
    };
    let (x2, x3) = (x * x, x * x * x);
    let y = if t <= 2222.0 {
        -1.1063814 * x3 - 1.34811020 * x2 + 2.18555832 * x - 0.20219683
    } else if t <= 4000.0 {
        -0.9549476 * x3 - 1.37418593 * x2 + 2.09137015 * x - 0.16748867
    } else {
        3.0817580 * x3 - 5.87338670 * x2 + 3.75112997 * x - 0.37001483
    };
    let (big_x, big_z) = (x / y, (1.0 - x - y) / y);
    let rgb = [
        3.2404542 * big_x - 1.5371385 - 0.4985314 * big_z,
        -0.9692660 * big_x + 1.8760108 + 0.0415560 * big_z,
        0.0556434 * big_x - 0.2040259 + 1.0572252 * big_z,
    ];
    rgb.map(|channel| channel.max(1e-6) as f32)
}
