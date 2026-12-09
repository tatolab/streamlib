// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The image a dome light lights the scene from, and the turn that takes a direction in the
//! stage's space into the image's own frame.

use crate::scene_drawing::{DrawnLightKind, DrawnTexture, SceneDrawing};

/// A dome light's latitude-longitude image as a renderer lights the scene from it.
#[derive(Debug, Clone, PartialEq)]
pub struct LaidOutEnvironment {
    /// The index of the dome light's record among the lights.
    pub light: usize,
    pub texture: DrawnTexture,
    /// The rows of the matrix taking a unit direction in the stage's space into the image's
    /// frame, OpenEXR's for a latitude-longitude map: +Y its top row, +Z the middle of its
    /// image and +X a quarter of the way across from its left edge.
    pub into_the_image: [[f32; 3]; 3],
    /// The light the dome sends where its image is white: its colour times its intensity, as
    /// the colour pass scales the image by and the camera sees it behind the scene.
    pub radiance: [f32; 3],
}

/// The environment `drawing` is lit from, if a dome light of it has a readable image: the turn
/// into its image follows the dome's own rotation, its top pole along the dome's +Y, or its
/// +Z where the dome says so.
pub fn laid_out_environment(drawing: &SceneDrawing) -> Option<LaidOutEnvironment> {
    let environment = drawing.environment.as_ref()?;
    let dome = drawing.lights.get(environment.light)?;
    let DrawnLightKind::Dome { pole_is_z } = dome.kind else {
        return None;
    };
    let [x, y, z] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|axis| {
        let turned = dome.world.transform_dir(axis.into()).normalize();
        [turned.x as f32, turned.y as f32, turned.z as f32]
    });
    // With its pole along the dome's +Z, the image's +Y is the dome's +Z and its +Z the dome's
    // -Y, as a Y-up frame turns to a Z-up one.
    let into_the_image = if pole_is_z {
        [x, z, y.map(|component| -component)]
    } else {
        [x, y, z]
    };
    Some(LaidOutEnvironment {
        light: environment.light,
        texture: environment.texture.clone(),
        into_the_image,
        radiance: dome.color.map(|channel| channel * dome.intensity),
    })
}
