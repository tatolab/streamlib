// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A `CameraCard` prim: a card a live video stands on inside the scene, cut out by a mask and
//! pushed into relief by a depth picture, which Scene Render is wired with.

use openusd::usd;

use super::{DrawnCard, number_of, world_transform};
use crate::scene_refusal::SceneRefusal;

/// How tall a card stands where it has no `height` authored, in scene units: a person's
/// height in metres.
pub const CARD_HEIGHT_DEFAULT: f32 = 1.7;

/// How far the nearest part of a card's depth picture comes toward its front where it has no
/// `relief` authored, in scene units.
pub const CARD_RELIEF_DEFAULT: f32 = 0.15;

/// The card `prim`: where it stands, how tall, how much relief its depth gives it, and whether
/// it casts a shadow, with the defaults for what it leaves unauthored.
pub fn drawn_card(stage: &usd::Stage, prim: &usd::Prim) -> Result<DrawnCard, SceneRefusal> {
    let number = |name: &str| number_of(&prim.attribute(name)).map(|value| value as f32);
    Ok(DrawnCard {
        path: prim.path().to_string(),
        world: world_transform(stage, prim.path())?,
        height: number("height").unwrap_or(CARD_HEIGHT_DEFAULT).max(0.0),
        relief: number("relief").unwrap_or(CARD_RELIEF_DEFAULT),
        cast_shadow: prim
            .attribute("castShadow")
            .get::<bool>()
            .ok()
            .flatten()
            .unwrap_or(true),
    })
}
