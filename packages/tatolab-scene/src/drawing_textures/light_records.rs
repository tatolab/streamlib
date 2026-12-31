// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The texels each light takes in the records texture.

use super::glow_a_light_stands_on::glows_the_lights_stand_on;
use super::{LaidOutEnvironment, Texel, flag};
use crate::scene_drawing::lights_and_camera::scale_of;
use crate::scene_drawing::{DrawnLight, DrawnLightKind, SceneDrawing};

/// How many texels a light takes in the records texture: its kind and size, its color and
/// whether it is lit from the environment's image, where it is and its cone's softness, which way
/// it faces and how soft its shadow's edges are, the two half sides of a rect or disk light's face with whether its image is sRGB,
/// and that image's index in `images`, or the glowing surface a rect light with no image stands on:
/// whether an image is what that surface gives off, how bright the light is to its own glow, and its
/// material's index and 1.
pub const TEXELS_PER_LIGHT: usize = 7;

/// The path of `light` and its kind as an editor names it.
pub fn light_named(light: &DrawnLight) -> (String, &'static str) {
    let kind = match light.kind {
        DrawnLightKind::Distant { .. } => "distant",
        DrawnLightKind::Sphere { .. } if light.cone_angle_degrees.is_some() => "spot",
        DrawnLightKind::Sphere { .. } => "sphere",
        DrawnLightKind::Rect { .. } => "rect",
        DrawnLightKind::Disk { .. } => "disk",
        DrawnLightKind::Dome { .. } => "dome",
    };
    (light.path.clone(), kind)
}

/// The kind number the record of `light` starts with, and the size it holds beside it.
fn light_kind_and_size(light: &DrawnLight) -> (f32, f32) {
    let [scale_x, scale_y, _] = scale_of(&light.world);
    let face_scale = (scale_x * scale_y).sqrt();
    match light.kind {
        // Its shadow's edges widen by the tangent of half the angle it is seen across, which a
        // quarter turn bounds.
        DrawnLightKind::Distant { angle_degrees } => {
            (0.0, (angle_degrees.min(90.0).to_radians() / 2.0).tan())
        }
        DrawnLightKind::Sphere { radius } => (1.0, radius),
        DrawnLightKind::Rect { width, height } => (2.0, (width * height).sqrt() / 2.0 * face_scale),
        DrawnLightKind::Disk { radius } => (3.0, radius * face_scale),
        DrawnLightKind::Dome { .. } => (4.0, 0.0),
    }
}

/// Pushes each of the drawing's lights' texels onto `records`, the dome light `environment` is
/// laid out from lit from its image, and a light's image named by its index in `images`.
pub(super) fn push_light_records(
    records: &mut Vec<Texel>,
    drawing: &SceneDrawing,
    environment: Option<&LaidOutEnvironment>,
) {
    let standing_on = glows_the_lights_stand_on(drawing);
    for (index, light) in drawing.lights.iter().enumerate() {
        let (kind, size) = light_kind_and_size(light);
        let cone = light
            .cone_angle_degrees
            .map_or(-2.0, |degrees| degrees.to_radians().cos());
        records.push([kind, light.intensity, cone, size]);
        let [r, g, b] = light.color;
        // The dome light the environment's image is of is lit from it.
        let lit_from_the_image = environment.is_some_and(|lit| lit.light == index);
        records.push([r, g, b, flag(lit_from_the_image)]);
        let at = light.world.transform([0.0; 3].into());
        // Beside where it is, how softly its cone's edge fades in.
        records.push([at.x as f32, at.y as f32, at.z as f32, light.cone_softness]);
        // A light faces its -Z.
        let facing = light
            .world
            .transform_dir([0.0, 0.0, -1.0].into())
            .normalize();
        // Beside which way it faces, how soft its shadow's edges are, or -1 for a light that
        // casts none.
        let shadow_softness = if light.casts_shadow {
            light.shadow_softness
        } else {
            -1.0
        };
        records.push([
            facing.x as f32,
            facing.y as f32,
            facing.z as f32,
            shadow_softness,
        ]);
        // The face a rect or disk light shines from, by the halves of its sides along the
        // light's +X and +Y: a disk's are its radius.
        let half_sides = match light.kind {
            DrawnLightKind::Rect { width, height } => [width / 2.0, height / 2.0],
            DrawnLightKind::Disk { radius } => [radius, radius],
            _ => [0.0, 0.0],
        };
        let image = light
            .texture
            .and_then(|texture| Some((drawing.textures.get(texture)?, texture)));
        let srgb = image.is_some_and(|(texture, _)| !texture.texels.is_float());
        let across = light
            .world
            .transform_dir([f64::from(half_sides[0]), 0.0, 0.0].into());
        records.push([
            across.x as f32,
            across.y as f32,
            across.z as f32,
            flag(srgb),
        ]);
        let up = light
            .world
            .transform_dir([0.0, f64::from(half_sides[1]), 0.0].into());
        records.push([up.x as f32, up.y as f32, up.z as f32, 0.0]);
        // The image's index in `images`, and 1 where the light has one.
        records.push(match (image, standing_on.get(index).copied().flatten()) {
            (Some((_, texture)), _) => [texture as f32, 0.0, 1.0, 0.0],
            (None, Some(glow)) => [
                flag(glow.is_an_image),
                glow.as_bright_as,
                0.0,
                glow.material as f32 + 1.0,
            ],
            (None, None) => [0.0; 4],
        });
    }
}
