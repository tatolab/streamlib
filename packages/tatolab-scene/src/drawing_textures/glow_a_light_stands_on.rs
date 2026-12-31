// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The glowing surface each rect light stands on, as a set's screen is lit: a light laid over the
//! surface, facing the way it does, stands in for the light the surface gives off.

use openusd::gf;

use crate::scene_drawing::{DrawnLight, DrawnLightKind, DrawnMesh, MaterialInput, SceneDrawing};

/// How many triangles a mesh may have for a light to be looked for on it: a screen or a lamp's
/// panel has a few, and looking through a whole model for each drawing would hold it up.
const MOST_TRIANGLES_LOOKED_THROUGH: usize = 4096;

/// The glow a light stands on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GlowStoodOn {
    /// The index of the surface's material in the drawing's.
    pub material: usize,
    /// The light's radiance over the surface's own, by the brightest channel of each, or 1 where
    /// an image is what the surface gives off.
    pub as_bright_as: f32,
    /// Whether an image is what the surface gives off, which its reflection shows and the light's
    /// face does not.
    pub is_an_image: bool,
}

/// How bright the surface of `mesh` glows by its brightest channel, or `None` for one that does not
/// glow; `Some(None)` where an image says.
fn glow_of(drawing: &SceneDrawing, mesh: &DrawnMesh) -> Option<(usize, Option<f32>)> {
    let material = mesh.material?;
    match &drawing.materials.get(material)?.emissive {
        MaterialInput::Texture(_) => Some((material, None)),
        MaterialInput::Value(color) => {
            let brightest = color.iter().copied().fold(0.0, f32::max);
            (brightest > 0.0).then_some((material, Some(brightest)))
        }
    }
}

/// Whether `light`'s face lies over the triangle whose middle is `middle` and whose front faces
/// `normal`, by what `a_light_stands_on` in the shaders tells a glowing pixel by.
fn stands_on(
    light: &DrawnLight,
    half_sides: [f32; 2],
    middle: gf::Vec3d,
    normal: gf::Vec3d,
) -> bool {
    let off = middle - light.world.transform([0.0; 3].into());
    let across = light
        .world
        .transform_dir([f64::from(half_sides[0]), 0.0, 0.0].into());
    let up = light
        .world
        .transform_dir([0.0, f64::from(half_sides[1]), 0.0].into());
    let facing = light
        .world
        .transform_dir([0.0, 0.0, -1.0].into())
        .normalize();
    let sides = [across.length(), up.length()];
    let reach = sides[0] + sides[1];
    reach > 0.0
        && normal.dot(facing) > 0.5
        && off.dot(facing).abs() < 0.1 * reach
        && off.dot(across).abs() / sides[0].max(1e-6) < sides[0] + 0.02 * reach
        && off.dot(up).abs() / sides[1].max(1e-6) < sides[1] + 0.02 * reach
}

/// Each of the triangles of `mesh` where it stands: its middle and the way its front faces.
fn faces_of(mesh: &DrawnMesh) -> impl Iterator<Item = (gf::Vec3d, gf::Vec3d)> {
    mesh.positions
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|corners| {
            let [a, b, c]: [gf::Vec3d; 3] =
                corners.map(|corner| mesh.world.transform(corner.map(f64::from).into()));
            let normal = (b - a).cross(c - a);
            (normal.length() > 0.0).then(|| ((a + b + c) * (1.0 / 3.0), normal.normalize()))
        })
}

/// Whether a rect or disk light that gives off light stands on any of `mesh`, which the light then
/// shines for: the shaders leave its glow to the light.
pub(super) fn a_light_stands_on_the_mesh(drawing: &SceneDrawing, mesh: &DrawnMesh) -> bool {
    let standing: Vec<(&DrawnLight, [f32; 2])> = drawing
        .lights
        .iter()
        .filter(|light| light.intensity > 0.0)
        .filter_map(|light| match light.kind {
            DrawnLightKind::Rect { width, height } => Some((light, [width / 2.0, height / 2.0])),
            DrawnLightKind::Disk { radius } => Some((light, [radius; 2])),
            _ => None,
        })
        .collect();
    !standing.is_empty()
        && faces_of(mesh).any(|(middle, normal)| {
            standing
                .iter()
                .any(|(light, half_sides)| stands_on(light, *half_sides, middle, normal))
        })
}

/// The glow each of the drawing's lights stands on, by the light's index: none for a light that is
/// no rect, has an image of its own or gives off nothing.
pub(super) fn glows_the_lights_stand_on(drawing: &SceneDrawing) -> Vec<Option<GlowStoodOn>> {
    let mut standing_on = vec![None; drawing.lights.len()];
    let looked_for: Vec<(usize, &DrawnLight, [f32; 2], f32)> = drawing
        .lights
        .iter()
        .enumerate()
        .filter_map(|(index, light)| {
            let DrawnLightKind::Rect { width, height } = light.kind else {
                return None;
            };
            let radiance = light.intensity * light.color.iter().copied().fold(0.0, f32::max);
            (light.texture.is_none() && radiance > 0.0).then_some((
                index,
                light,
                [width / 2.0, height / 2.0],
                radiance,
            ))
        })
        .collect();
    if looked_for.is_empty() {
        return standing_on;
    }
    for mesh in &drawing.meshes {
        if mesh.positions.len() / 3 > MOST_TRIANGLES_LOOKED_THROUGH {
            continue;
        }
        let Some((material, glow)) = glow_of(drawing, mesh) else {
            continue;
        };
        for (middle, normal) in faces_of(mesh) {
            for (index, light, half_sides, radiance) in &looked_for {
                if standing_on[*index].is_none() && stands_on(light, *half_sides, middle, normal) {
                    standing_on[*index] = Some(GlowStoodOn {
                        material,
                        as_bright_as: glow.map_or(1.0, |glow| radiance / glow),
                        is_an_image: glow.is_none(),
                    });
                }
            }
        }
    }
    standing_on
}
