// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each glowing object of a drawing sends around it, told apart from the picture: how much
//! of its surface faces each way and how bright it is, so the light reaching any point is worked
//! out from a few numbers, whichever side of the object the picture shows.

use openusd::gf::{Mat4d, Vec3d};

use super::DrawingTextures;
use super::displaced_surfaces::heights_moving;
use super::drawn_grid_kind::DrawnGridKind;
use crate::scene_drawing::{DrawnMesh, MaterialInput, SceneDrawing};

/// The most parts one mesh is told in: a long tube or a string of bulbs sends its light from all
/// along it.
const MOST_PARTS: usize = 8;
/// How many times longer than wide a part is before it is halved.
const LONG_FOR_ITS_WIDTH: f64 = 2.0;
/// The share of its box's surface a part fills, below which it is taken for things apart, and halved.
const SPARSE_IN_ITS_BOX: f64 = 0.25;

/// The most triangles of a mesh told: its parts are found again with each drawing, and a larger
/// one would hold that up.
pub(super) const MOST_TRIANGLES_TOLD: usize = 200_000;

/// How many floats `floats_of_the_glowing_parts` gives for each part.
pub const FLOATS_PER_GLOWING_PART: usize = 16;

/// A part of a mesh that glows with one color all over, in the mesh's own space.
///
/// Seen from the unit direction `v`, its front faces cover `(sqrt(v Q v) + v . F) / 2` of area:
/// exactly for a flat panel, within a few percent for a ball and a fifth for a box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlowingPart {
    /// The index of its mesh's record.
    pub record: usize,
    /// Which instanced object its mesh is of, if one, by its place among the drawing's.
    pub object: Option<usize>,
    /// The light every point of it sends, linear.
    pub radiance: [f32; 3],
    /// The middle of its surface.
    middle: Vec3d,
    /// `F`: its triangles' normals, each as long as the triangle's area, summed; zero for one
    /// closed all around, or that shines from both of its sides.
    facing: Vec3d,
    /// `Q`, row by row: its area times the sum of each triangle's normal by itself, by its area.
    spread: [[f64; 3]; 3],
}

/// One triangle: its middle and its normal, as long as its area.
#[derive(Clone, Copy)]
struct Triangle {
    middle: Vec3d,
    normal: Vec3d,
}

/// The lowest and the highest corner of the box the middles of `triangles` fill.
fn box_of(triangles: &[Triangle]) -> ([f64; 3], [f64; 3]) {
    let mut lowest = [f64::INFINITY; 3];
    let mut highest = [f64::NEG_INFINITY; 3];
    for triangle in triangles {
        let at: [f64; 3] = triangle.middle.into();
        for axis in 0..3 {
            lowest[axis] = lowest[axis].min(at[axis]);
            highest[axis] = highest[axis].max(at[axis]);
        }
    }
    (lowest, highest)
}

/// Halves `triangles` across the longest side of their box, again and again, until each part is
/// about as long as it is wide or `most` parts are made, and gives each to `told`.
fn in_parts(triangles: &mut [Triangle], most: usize, told: &mut impl FnMut(&[Triangle])) {
    let (lowest, highest) = box_of(triangles);
    let sides: [f64; 3] = std::array::from_fn(|axis| highest[axis] - lowest[axis]);
    let mut by_length = [0, 1, 2];
    by_length.sort_by(|one, other| sides[*other].total_cmp(&sides[*one]));
    let [longest, second, shortest] = by_length.map(|axis| sides[axis]);
    let area: f64 = triangles
        .iter()
        .map(|triangle| triangle.normal.length())
        .sum();
    let around = 2.0 * (longest * second + second * shortest + shortest * longest);
    let is_one = longest <= LONG_FOR_ITS_WIDTH * second && area >= SPARSE_IN_ITS_BOX * around;
    if most < 2 || triangles.len() < 4 || is_one {
        told(triangles);
        return;
    }
    let along = |triangle: &Triangle| triangle.middle[by_length[0]];
    let half = f64::midpoint(lowest[by_length[0]], highest[by_length[0]]);
    triangles.sort_unstable_by(|one, other| along(one).total_cmp(&along(other)));
    let split = triangles.partition_point(|triangle| along(triangle) < half);
    let (before, after) = triangles.split_at_mut(split.clamp(1, triangles.len() - 1));
    in_parts(before, most / 2, told);
    in_parts(after, most / 2, told);
}

/// The parts `mesh`, laid out as record `record` of kind `kind`, glows in: none for one that does
/// not glow, whose glow an image says, that is see-through or cut away in any part, whose points a
/// skin, blend shapes or heights move.
pub(super) fn glowing_parts_of(
    drawing: &SceneDrawing,
    mesh: &DrawnMesh,
    kind: DrawnGridKind,
    record: usize,
) -> Vec<GlowingPart> {
    let object = match kind {
        DrawnGridKind::Mesh => None,
        DrawnGridKind::Instanced { object } => Some(object),
        _ => return Vec::new(),
    };
    let Some(material) = mesh.material.and_then(|index| drawing.materials.get(index)) else {
        return Vec::new();
    };
    let MaterialInput::Value(radiance) = &material.emissive else {
        return Vec::new();
    };
    let is_all_there = matches!(material.opacity, MaterialInput::Value(opacity) if opacity >= 1.0);
    let radiance = [radiance[0], radiance[1], radiance[2]];
    if radiance.iter().all(|channel| *channel <= 0.0)
        || !is_all_there
        || heights_moving(drawing, mesh, kind).is_some()
        || mesh.skin.is_some()
        || mesh.blend_shapes.is_some()
        || mesh.positions.len() / 3 > MOST_TRIANGLES_TOLD
    {
        return Vec::new();
    }
    let mut triangles: Vec<Triangle> = mesh
        .positions
        .as_chunks::<3>()
        .0
        .iter()
        .map(|corners| {
            let [a, b, c]: [Vec3d; 3] = corners.map(|corner| corner.map(f64::from).into());
            Triangle {
                middle: (a + b + c) * (1.0 / 3.0),
                normal: (b - a).cross(c - a) * 0.5,
            }
        })
        .filter(|triangle| triangle.normal.length() > 0.0)
        .collect();
    let mut parts = Vec::new();
    if triangles.is_empty() {
        return parts;
    }
    in_parts(&mut triangles, MOST_PARTS, &mut |triangles| {
        let mut area = 0.0;
        let mut middle = Vec3d::from([0.0; 3]);
        let mut facing = Vec3d::from([0.0; 3]);
        let mut spread = [[0.0; 3]; 3];
        for triangle in triangles {
            let of_it = triangle.normal.length();
            area += of_it;
            middle += triangle.middle * of_it;
            facing += triangle.normal;
            for (row, across) in spread.iter_mut().enumerate() {
                for (column, sum) in across.iter_mut().enumerate() {
                    *sum += triangle.normal[row] * triangle.normal[column] / of_it;
                }
            }
        }
        // A sheet shining from both sides covers as much from behind as from the front; a closed
        // surface hides its own back.
        let both_sides = if mesh.double_sided {
            1.0 + facing.length() / area
        } else {
            1.0
        };
        parts.push(GlowingPart {
            record,
            object,
            radiance,
            middle: middle * (1.0 / area),
            facing: if mesh.double_sided {
                Vec3d::from([0.0; 3])
            } else {
                facing
            },
            spread: spread.map(|row| row.map(|sum| sum * area * both_sides * both_sides)),
        });
    });
    parts
}

/// What takes an area's normal, as long as the area, along with a surface `world` places: the
/// cofactors of its rotation and scale, for a normal multiplied as a row.
fn areas_placed_by(world: &Mat4d) -> [[f64; 3]; 3] {
    let at = |row: usize, column: usize| world[(row % 3, column % 3)];
    std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            at(row + 1, column + 1) * at(row + 2, column + 2)
                - at(row + 1, column + 2) * at(row + 2, column + 1)
        })
    })
}

impl DrawingTextures {
    /// Each glowing part where its mesh stands now, but those of a hidden mesh and of one a rect or disk
    /// light stands on, which already sends its light, as `FLOATS_PER_GLOWING_PART` floats: its middle
    /// and the instanced object it is of, or -1; `F` and `Q`'s zz; its xx, xy, xz and yy; the light
    /// it sends and `Q`'s yz. `Q` is its own transpose, so these are all of it.
    pub fn floats_of_the_glowing_parts(&self) -> Vec<f32> {
        let mut floats = Vec::with_capacity(self.glowing_parts.len() * FLOATS_PER_GLOWING_PART);
        for part in self.glowing_parts.iter() {
            if self.lights_on_glows.has_one_on(part.record) {
                continue;
            }
            let Some(placed) =
                (self.placed_records.get(part.record)).filter(|placed| !placed.is_hidden)
            else {
                continue;
            };
            let areas = areas_placed_by(&placed.world);
            // A mirrored placing turns the triangles over, and they are drawn turned back.
            let turned = if (0..3)
                .map(|column| areas[0][column] * placed.world[(0, column)])
                .sum::<f64>()
                < 0.0
            {
                -1.0
            } else {
                1.0
            };
            let facing: [f64; 3] = std::array::from_fn(|column| {
                turned
                    * (0..3)
                        .map(|row| part.facing[row] * areas[row][column])
                        .sum::<f64>()
            });
            let spread = |one: usize, other: usize| -> f64 {
                (0..3)
                    .flat_map(|row| (0..3).map(move |column| (row, column)))
                    .map(|(row, column)| {
                        areas[row][one] * part.spread[row][column] * areas[column][other]
                    })
                    .sum()
            };
            let middle: [f64; 3] = placed.world.transform(part.middle).into();
            let [red, green, blue] = part.radiance;
            floats.extend(middle.map(|along| along as f32));
            floats.push(part.object.map_or(-1.0, |object| object as f32));
            floats.extend(facing.map(|along| along as f32));
            floats.push(spread(2, 2) as f32);
            floats.extend(
                [spread(0, 0), spread(0, 1), spread(0, 2), spread(1, 1)].map(|sum| sum as f32),
            );
            floats.extend([red, green, blue, spread(1, 2) as f32]);
        }
        floats
    }
}
