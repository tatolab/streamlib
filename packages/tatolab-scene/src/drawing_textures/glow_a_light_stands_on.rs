// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The glowing surface each rect light stands on, as a set's screen is lit: a light laid over the
//! surface, facing the way it does, stands in for the light the surface gives off.

use std::cell::LazyCell;

use openusd::gf;

use super::glowing_objects::MOST_TRIANGLES_TOLD;
use super::laid_out_vertices::Vertices;
use super::light_records::{PlacedLight, TEXEL_OF_THE_IMAGE_OR_GLOW, TEXELS_PER_LIGHT};
use super::moved_meshes::PlacedRecord;
use super::{DrawingTextures, FLOATS_PER_CORNER, TEXELS_PER_MESH, Texel, flag};
use crate::scene_drawing::{DrawnMesh, MaterialInput, SceneDrawing};

/// How many triangles a mesh may have for a rect light on it to shine as the mesh glows: a screen
/// or a lamp's panel has a few.
const MOST_TRIANGLES_SHONE_FOR: usize = 4096;
/// The texel of a mesh's record whose second number says whether its glow is told in
/// `glowing_parts`.
pub(super) const TEXEL_OF_THE_GLOW_TOLD: usize = 12;

/// How a mesh a light may stand on glows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlowToStandOn {
    /// The index of its material in the drawing's.
    material: usize,
    /// How bright it is by its brightest channel, or `None` where an image says.
    brightest: Option<f32>,
    /// Whether a rect light on it shines as the mesh glows.
    is_shone_for: bool,
    /// Whether its light is worked out from its parts while no light stands on it.
    pub(super) is_told_in_parts: bool,
}

/// How `mesh` glows, whose light is worked out from its parts where it `is_told_in_parts`, or
/// `None` for one that does not glow or is too large to look for lights on.
pub(super) fn glow_to_stand_on(
    drawing: &SceneDrawing,
    mesh: &DrawnMesh,
    is_told_in_parts: bool,
) -> Option<GlowToStandOn> {
    let triangles = mesh.positions.len() / 3;
    let material = mesh.material?;
    let brightest = match &drawing.materials.get(material)?.emissive {
        MaterialInput::Texture(_) => None,
        MaterialInput::Value(color) => {
            let brightest = color.iter().copied().fold(0.0, f32::max);
            if brightest <= 0.0 {
                return None;
            }
            Some(brightest)
        }
    };
    (triangles <= MOST_TRIANGLES_TOLD).then_some(GlowToStandOn {
        material,
        brightest,
        is_shone_for: triangles <= MOST_TRIANGLES_SHONE_FOR,
        is_told_in_parts,
    })
}

/// A light's face where it stands, to tell many triangles by.
struct FaceOfALight {
    middle: gf::Vec3d,
    facing: gf::Vec3d,
    across: gf::Vec3d,
    up: gf::Vec3d,
    /// How long `across` and `up` are.
    sides: [f64; 2],
}

impl FaceOfALight {
    fn of(light: &PlacedLight) -> Self {
        let along = |way: [f64; 3]| light.world.transform_dir(way.into());
        let [across, up] = light.half_sides.map(f64::from);
        let (across, up) = (along([across, 0.0, 0.0]), along([0.0, up, 0.0]));
        Self {
            middle: light.world.transform([0.0; 3].into()),
            facing: along([0.0, 0.0, -1.0]).normalize(),
            across,
            up,
            sides: [across.length(), up.length()],
        }
    }

    /// What tells where the points of a mesh `world` places lie beside it, read once for them all.
    fn beside_the_points_of(&self, world: &gf::Mat4d) -> BesideThePointsOfAMesh {
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            .map(|axis| world.transform_dir(axis.into()));
        let off = world.transform([0.0; 3].into()) - self.middle;
        let reach = self.sides[0] + self.sides[1];
        let along = |way: gf::Vec3d, most: f64| {
            let [x, y, z] = axes.map(|axis| axis.dot(way));
            (([x, y, z], off.dot(way)), most)
        };
        let side =
            |way: gf::Vec3d, long: f64| along(way * (1.0 / long.max(1e-6)), long + 0.02 * reach);
        BesideThePointsOfAMesh([
            along(self.facing, 0.1 * reach),
            side(self.across, self.sides[0]),
            side(self.up, self.sides[1]),
        ])
    }
}

/// How far a point of a mesh is from the middle of a light's face along each of three ways, the one
/// it faces first: what the point's own numbers count for along the way and where the mesh's own
/// origin is, and how far off the face still lies over the point.
struct BesideThePointsOfAMesh([(([f64; 3], f64), f64); 3]);

impl BesideThePointsOfAMesh {
    /// How far the face lies off a triangle whose middle is at `point`, or `None` where it does not lie
    /// over that, by what `a_light_stands_on` in the shaders tells a glowing pixel by, beside the
    /// way the triangle's front faces.
    fn lies_off(&self, [x, y, z]: [f64; 3]) -> Option<f64> {
        let [how_far, across, up] = self.0.map(|(([of_x, of_y, of_z], origin), most)| {
            ((x * of_x + y * of_y + z * of_z + origin).abs(), most)
        });
        let lies_over = [how_far, across, up].iter().all(|(far, most)| far < most);
        lies_over.then_some(how_far.0)
    }
}

/// The way the front of the triangle of `corners` that `world` places faces, or `None` for one with no
/// area.
fn facing_of(world: &gf::Mat4d, corners: [gf::Vec3d; 3]) -> Option<gf::Vec3d> {
    let [a, b, c] = corners.map(|corner| world.transform(corner));
    let normal = (b - a).cross(c - a);
    (normal.length() > 0.0).then(|| normal.normalize())
}

/// Whether `light`'s face may lie over anything in the box `local_bounds` of the space `world`
/// places: within what `lies_off` takes along the way it faces and along each of its sides.
fn may_stand_in_the_box(
    light: &PlacedLight,
    local_bounds: &gf::Range3d,
    world: &gf::Mat4d,
) -> bool {
    let [across, up] = light.half_sides.map(f64::from);
    if !light.shines() || across <= 0.0 || up <= 0.0 || local_bounds.is_empty() {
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

/// How far `light` stands off the nearest it stands on of the triangles whose corners' floats are
/// `corners`, which `world` places, or `None` where it stands on none.
fn stands_off_the_grid(light: &PlacedLight, corners: &[f32], world: &gf::Mat4d) -> Option<f64> {
    let face = FaceOfALight::of(light);
    let beside = face.beside_the_points_of(world);
    let (corners, _) = corners.as_chunks::<FLOATS_PER_CORNER>();
    let (triangles, _) = corners.as_chunks::<3>();
    triangles
        .iter()
        .filter_map(|corners| {
            let corners = corners.map(|[x, y, z, ..]| gf::Vec3d::from([x, y, z].map(f64::from)));
            let [a, b, c] = corners;
            // Most lie elsewhere, which their middles tell alone.
            let how_far = beside.lies_off(((a + b + c) * (1.0 / 3.0)).into())?;
            let normal = facing_of(world, corners)?;
            (normal.dot(face.facing) > 0.5).then_some(how_far)
        })
        .min_by(f64::total_cmp)
}

/// A ball that holds a thing, which tells most lights and meshes apart at once.
struct Ball {
    middle: gf::Vec3d,
    radius: f64,
}

/// How far a number of where a light lies beside a mesh may be from what it was, as a share of it or
/// of 1, and lie as it did: what placing both anew rounds them by.
const AS_BEFORE_WITHIN: f64 = 1e-9;

/// Whether `light` lies beside `mesh` as the two did `before`, such as a lamp of a car that drives on.
fn lies_beside_it_as_before(
    before: (&PlacedLight, &PlacedRecord),
    (light, mesh): (&PlacedLight, &PlacedRecord),
) -> bool {
    if before.0.is_hidden || before.1.is_hidden {
        return false;
    }
    let beside = |light: &gf::Mat4d, mesh: &gf::Mat4d| {
        mesh.inverse_above(0.0)
            .map(|into_its_space| *light * into_its_space)
    };
    let (Some(was), Some(is)) = (
        beside(&before.0.world, &before.1.world),
        beside(&light.world, &mesh.world),
    ) else {
        return false;
    };
    (was.0.iter().zip(&is.0))
        .all(|(was, is)| (was - is).abs() <= AS_BEFORE_WITHIN * was.abs().max(1.0))
}

impl Ball {
    /// Around the box `local_bounds` of the space `world` places.
    fn around(local_bounds: &gf::Range3d, world: &gf::Mat4d) -> Self {
        let size: [f64; 3] = local_bounds.size().into();
        Self {
            middle: world.transform(local_bounds.midpoint()),
            radius: (0..3)
                .map(|axis| {
                    let mut half = [0.0; 3];
                    half[axis] = size[axis] / 2.0;
                    world.transform_dir(half.into()).length()
                })
                .sum(),
        }
    }

    /// Around all that `light` may stand on, by what `lies_off` takes.
    fn a_light_stands_in(light: &PlacedLight) -> Self {
        let [across, up] = light.half_sides.map(f64::from);
        let long = |side: [f64; 3]| light.world.transform_dir(side.into()).length();
        Self {
            middle: light.world.transform([0.0; 3].into()),
            // Its half sides, and what is taken past them and before and behind it.
            radius: 1.2 * (long([across, 0.0, 0.0]) + long([0.0, up, 0.0])),
        }
    }

    fn touches(&self, other: &Self) -> bool {
        (self.middle - other.middle).length() <= self.radius + other.radius
    }
}

/// A rect or disk light that gives off light and a mesh record it stands on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LightOnAGlow {
    light: usize,
    record: usize,
    /// How far the light's face is from the nearest of the mesh it lies over.
    how_far: f64,
}

/// Each light that stands on a mesh, in the order of the records: a light may stand on several, and
/// several on one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LightsOnGlows(Vec<LightOnAGlow>);

impl LightsOnGlows {
    /// Which of `lights` stand on which of `placed`, whose corners `vertices` hold. What `kept` says
    /// of a light and a mesh that stand where they did when it was found is taken from it.
    pub(super) fn found(
        lights: &[PlacedLight],
        placed: &[PlacedRecord],
        vertices: &Vertices,
        kept: Option<(&Self, &[PlacedLight], &[PlacedRecord])>,
    ) -> Self {
        // Only a light with a face stands on anything.
        let with_a_face: Vec<(usize, &PlacedLight, Ball)> = (lights.iter().enumerate())
            .filter(|(_, light)| light.shines() && light.half_sides[0] > 0.0)
            .map(|(index, light)| (index, light, Ball::a_light_stands_in(light)))
            .collect();
        let stood_as_now: Vec<bool> = (lights.iter().enumerate())
            .map(|(index, light)| {
                kept.is_some_and(|(_, before, _)| {
                    (before[index].world, before[index].is_hidden) == (light.world, light.is_hidden)
                })
            })
            .collect();
        let moved: Vec<_> = (with_a_face.iter())
            .filter(|(index, ..)| !stood_as_now[*index])
            .collect();
        let mut before = kept.map_or(&[][..], |(before, ..)| &before.0);
        let mut found = Vec::new();
        for (record, (mesh, grid)) in placed.iter().zip(&vertices.grids).enumerate() {
            if mesh.glow.is_none() || mesh.is_hidden {
                continue;
            }
            // What is found is in the order of the records.
            before = &before[before.partition_point(|stood| stood.record < record)..];
            // Worked out once for all the lights it is compared with, and only where there are any.
            let held_in = LazyCell::new(|| Ball::around(&grid.local_bounds, &mesh.world));
            let stands_on_it = |(index, light, reached): &(usize, &PlacedLight, Ball)| {
                let floats =
                    grid.corners.start * FLOATS_PER_CORNER..grid.corners.end * FLOATS_PER_CORNER;
                let corners = || vertices.floats.get(floats).unwrap_or_default();
                let may_stand_on_it = reached.touches(&held_in)
                    && may_stand_in_the_box(light, &grid.local_bounds, &mesh.world);
                if !may_stand_on_it {
                    return None;
                }
                let told_before = kept.filter(|(_, lights, placed)| {
                    lies_beside_it_as_before((&lights[*index], &placed[record]), (light, mesh))
                });
                let how_far = if told_before.is_some() {
                    (before.iter())
                        .take_while(|stood| stood.record == record)
                        .find(|stood| stood.light == *index)?
                        .how_far
                } else {
                    stands_off_the_grid(light, corners(), &mesh.world)?
                };
                Some(LightOnAGlow {
                    light: *index,
                    record,
                    how_far,
                })
            };
            if !kept.is_some_and(|(_, _, before)| {
                before[record].world == mesh.world && !before[record].is_hidden
            }) {
                found.extend(with_a_face.iter().filter_map(stands_on_it));
                continue;
            }
            let first = found.len();
            found.extend(
                (before.iter())
                    .take_while(|stood| stood.record == record)
                    .filter(|stood| stood_as_now[stood.light]),
            );
            found.extend(moved.iter().copied().filter_map(stands_on_it));
            found[first..].sort_unstable_by_key(|stood| stood.light);
        }
        Self(found)
    }

    /// Whether a light stands on the mesh of `record`, which leaves its glow to the light.
    pub(super) fn has_one_on(&self, record: usize) -> bool {
        self.0.iter().any(|stood| stood.record == record)
    }

    /// Writes into `records`' texels what the shaders tell each glow and each light by: whether a
    /// mesh's glow is told in parts, and what glow a rect light with no image stands on and how
    /// bright the light is to it.
    pub(super) fn write_into(
        &self,
        records: &mut [Texel],
        placed: &[PlacedRecord],
        lights: &[PlacedLight],
        first_light_texel: usize,
    ) {
        for (record, mesh) in placed.iter().enumerate() {
            if let Some(glow) = &mesh.glow
                && let Some(texel) =
                    records.get_mut(record * TEXELS_PER_MESH + TEXEL_OF_THE_GLOW_TOLD)
            {
                texel[1] = flag(glow.is_told_in_parts && !self.has_one_on(record));
            }
        }
        for (index, light) in lights.iter().enumerate() {
            let Some(radiance) = light.radiance_like_a_glow else {
                continue;
            };
            // A sign over lit windows has them behind it: its light is the sign's.
            let stood_on = (self.0.iter())
                .filter(|stood| stood.light == index)
                .filter_map(|stood| Some((stood.how_far, placed.get(stood.record)?.glow?)))
                .filter(|(_, glow)| glow.is_shone_for)
                .min_by(|(one, _), (other, _)| one.total_cmp(other))
                .map(|(_, glow)| glow);
            let at = first_light_texel + index * TEXELS_PER_LIGHT + TEXEL_OF_THE_IMAGE_OR_GLOW;
            if let Some(texel) = records.get_mut(at) {
                *texel = stood_on.map_or([0.0; 4], |glow| {
                    let as_bright_as = glow.brightest.map_or(1.0, |brightest| radiance / brightest);
                    // Its reflection shows an image, which the light's face does not.
                    let is_an_image = flag(glow.brightest.is_none());
                    [is_an_image, as_bright_as, 0.0, glow.material as f32 + 1.0]
                });
            }
        }
    }
}

impl DrawingTextures {
    /// Finds the glows the lights stand on again after a move of some of its meshes and lights from
    /// where `before` had them, and writes what changed of them into the records.
    pub(super) fn stand_the_lights_again(&mut self, before: &Self) {
        let kept = (
            &before.lights_on_glows,
            &before.placed_lights[..],
            &before.placed_records[..],
        );
        let found = LightsOnGlows::found(
            &self.placed_lights,
            &self.placed_records,
            &self.vertices,
            Some(kept),
        );
        if found != self.lights_on_glows {
            found.write_into(
                self.records.texels.as_chunks_mut::<4>().0,
                &self.placed_records,
                &self.placed_lights,
                self.first_light_texel,
            );
            self.lights_on_glows = found;
        }
    }
}
