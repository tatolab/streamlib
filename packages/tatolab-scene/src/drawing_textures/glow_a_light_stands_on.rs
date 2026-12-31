// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The glowing surface each rect light stands on, as a set's screen is lit: a light laid over the
//! surface, facing the way it does, stands in for the light the surface gives off.

use openusd::gf;

use super::FLOATS_PER_CORNER;
use super::glowing_objects::MOST_TRIANGLES_TOLD;
use super::light_records::PlacedLight;
use crate::scene_drawing::{DrawnLightKind, DrawnMesh, MaterialInput, SceneDrawing};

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
fn stands_on(light: &PlacedLight, middle: gf::Vec3d, normal: gf::Vec3d) -> bool {
    let off = middle - light.world.transform([0.0; 3].into());
    let across = light
        .world
        .transform_dir([f64::from(light.half_sides[0]), 0.0, 0.0].into());
    let up = light
        .world
        .transform_dir([0.0, f64::from(light.half_sides[1]), 0.0].into());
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
    (mesh.positions.as_chunks::<3>().0.iter()).filter_map(|corners| face_of(&mesh.world, *corners))
}

/// The middle of the triangle of `corners` that `world` places and the way its front faces, or
/// `None` for one with no area.
fn face_of(world: &gf::Mat4d, corners: [[f32; 3]; 3]) -> Option<(gf::Vec3d, gf::Vec3d)> {
    let [a, b, c]: [gf::Vec3d; 3] =
        corners.map(|corner| world.transform(corner.map(f64::from).into()));
    let normal = (b - a).cross(c - a);
    (normal.length() > 0.0).then(|| ((a + b + c) * (1.0 / 3.0), normal.normalize()))
}

/// Whether a light may stand on `mesh`: one that glows, as the drawing tells its light from its
/// triangles.
pub(super) fn is_a_glow_to_stand_on(drawing: &SceneDrawing, mesh: &DrawnMesh) -> bool {
    mesh.positions.len() / 3 <= MOST_TRIANGLES_TOLD && glow_of(drawing, mesh).is_some()
}

/// Whether `light`'s face may lie over anything in the box `local_bounds` of the space `world`
/// places: within what `stands_on` takes along the way it faces and along each of its sides.
pub(super) fn may_stand_in_the_box(
    light: &PlacedLight,
    local_bounds: &gf::Range3d,
    world: &gf::Mat4d,
) -> bool {
    let [across, up] = light.half_sides.map(f64::from);
    if !light.shines || across <= 0.0 || up <= 0.0 || local_bounds.is_empty() {
        return false;
    }
    let along = |way: [f64; 3]| light.world.transform_dir(way.into());
    let (across, up) = (along([across, 0.0, 0.0]), along([0.0, up, 0.0]));
    let reach = across.length() + up.length();
    let middle = world.transform(local_bounds.midpoint()) - light.world.transform([0.0; 3].into());
    let size: [f64; 3] = local_bounds.size().into();
    let half_sides_of_the_box: [gf::Vec3d; 3] = std::array::from_fn(|axis| {
        let mut half = [0.0; 3];
        half[axis] = size[axis] / 2.0;
        world.transform_dir(half.into())
    });
    [
        (along([0.0, 0.0, -1.0]), 0.1 * reach),
        (across, across.length() + 0.02 * reach),
        (up, up.length() + 0.02 * reach),
    ]
    .into_iter()
    .all(|(way, most)| {
        let way = way.normalize();
        let half = |side: &gf::Vec3d| side.dot(way).abs();
        middle.dot(way).abs() <= most + half_sides_of_the_box.iter().map(half).sum::<f64>()
    })
}

/// Whether `light` stands on any of the triangles whose corners' floats are `corners`, which
/// `world` places.
pub(super) fn stands_on_the_grid(light: &PlacedLight, corners: &[f32], world: &gf::Mat4d) -> bool {
    let (corners, _) = corners.as_chunks::<FLOATS_PER_CORNER>();
    let (triangles, _) = corners.as_chunks::<3>();
    triangles
        .iter()
        .filter_map(|corners| face_of(world, corners.map(|[x, y, z, ..]| [x, y, z])))
        .any(|(middle, normal)| stands_on(light, middle, normal))
}

/// Whether a rect or disk light that gives off light stands on any of `mesh`, which the light then
/// shines for: the shaders leave its glow to the light.
pub(super) fn a_light_stands_on_the_mesh(drawing: &SceneDrawing, mesh: &DrawnMesh) -> bool {
    let standing: Vec<PlacedLight> = drawing
        .lights
        .iter()
        .filter(|light| {
            matches!(
                light.kind,
                DrawnLightKind::Rect { .. } | DrawnLightKind::Disk { .. }
            )
        })
        .map(PlacedLight::of)
        .filter(|light| light.shines)
        .collect();
    !standing.is_empty()
        && faces_of(mesh).any(|(middle, normal)| {
            standing
                .iter()
                .any(|light| stands_on(light, middle, normal))
        })
}

/// The glow each of the drawing's lights stands on, by the light's index: none for a light that is
/// no rect, has an image of its own or gives off nothing.
pub(super) fn glows_the_lights_stand_on(drawing: &SceneDrawing) -> Vec<Option<GlowStoodOn>> {
    let mut standing_on = vec![None; drawing.lights.len()];
    let looked_for: Vec<(usize, PlacedLight, f32)> = drawing
        .lights
        .iter()
        .enumerate()
        .filter_map(|(index, light)| {
            if !matches!(light.kind, DrawnLightKind::Rect { .. }) {
                return None;
            }
            let radiance = light.intensity * light.color.iter().copied().fold(0.0, f32::max);
            (light.texture.is_none() && radiance > 0.0).then_some((
                index,
                PlacedLight::of(light),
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
            for (index, light, radiance) in &looked_for {
                if standing_on[*index].is_none() && stands_on(light, middle, normal) {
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
