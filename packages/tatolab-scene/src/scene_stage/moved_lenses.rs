// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The lenses of the cameras an animation plays or a wire drives, read for each picture without the
//! rest of the stage: a pull of focus, a zoom.

use std::collections::HashMap;

use openusd::{tf, usd};

use super::moved_poses::{ValueRead, WhatMoves, number_in};
use crate::scene_drawing::lights_and_camera::LENS_ATTRIBUTES;
use crate::scene_refusal::SceneRefusal;

const CAMERA: &str = "Camera";

/// Whether `attribute` may be one of a camera's lens.
pub(super) fn can_be_of_a_lens(attribute: &str) -> bool {
    LENS_ATTRIBUTES.iter().any(|(name, _)| *name == attribute)
}

/// Whether `attribute` of `prim` does nothing but change a camera's lens.
pub(super) fn only_changes_a_lens(prim: &usd::Prim, attribute: &str) -> Result<bool, SceneRefusal> {
    Ok(can_be_of_a_lens(attribute) && is_a_camera(prim)?)
}

pub(super) fn is_a_camera(prim: &usd::Prim) -> Result<bool, SceneRefusal> {
    let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
    Ok(type_name.as_ref().map(tf::Token::as_str) == Some(CAMERA))
}

/// Each camera whose lens moves, by its path, and what each of `LENS_ATTRIBUTES` is.
pub(super) struct MovedLenses(Vec<(String, [ValueRead; LENS_ATTRIBUTES.len()])>);

impl MovedLenses {
    pub(super) fn of(prims: &[usd::Prim], what_moves: &WhatMoves) -> Result<Self, SceneRefusal> {
        (prims.iter())
            .map(|prim| {
                let [focal_length, f_stop, focus_distance] =
                    LENS_ATTRIBUTES.map(|(name, _)| ValueRead::of(prim, name, what_moves));
                Ok((
                    prim.path().to_string(),
                    [focal_length?, f_stop?, focus_distance?],
                ))
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// What each of `LENS_ATTRIBUTES` is now, by the camera's path.
    pub(super) fn now(
        &self,
    ) -> Result<HashMap<String, [f32; LENS_ATTRIBUTES.len()]>, SceneRefusal> {
        let mut lenses = HashMap::new();
        for (path, read) in &self.0 {
            let mut lens = LENS_ATTRIBUTES.map(|(_, default)| default);
            for (value, read) in lens.iter_mut().zip(read) {
                if let Some(number) = read.now()?.and_then(number_in) {
                    *value = number;
                }
            }
            lenses.insert(path.clone(), lens);
        }
        Ok(lenses)
    }
}
