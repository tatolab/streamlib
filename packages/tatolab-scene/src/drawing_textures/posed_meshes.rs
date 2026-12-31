// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mesh's pose, the weights of its blend shapes and the transforms of its joints, as its records
//! hold it, and the box the mesh fills in that pose, found without going over its corners.

use openusd::gf::{Mat4d, Range3d, Vec3d};

use super::{TEXELS_PER_JOINT, Texel, WEIGHTS_PER_TEXEL};
use crate::scene_drawing::DrawnMesh;

/// The texels of a mesh's record that name its blend shapes and its skin: how many weights or
/// joints it has, and where the first is.
const TEXEL_OF_THE_BLEND_SHAPES: usize = 9;
const TEXEL_OF_THE_SKIN: usize = 10;

/// A mesh's blend shapes' weights in the texels its record names.
pub(super) fn weight_texels(weights: &[f32]) -> impl Iterator<Item = Texel> {
    weights.chunks(WEIGHTS_PER_TEXEL).map(|some| {
        let mut texel = [0.0; 4];
        texel[..some.len()].copy_from_slice(some);
        texel
    })
}

/// Each of a mesh's joints as the first three columns of its transform, which multiplies a row.
pub(super) fn joint_texels(joints: &[Mat4d]) -> impl Iterator<Item = Texel> {
    joints.iter().flat_map(|joint| {
        (0..TEXELS_PER_JOINT).map(|column| std::array::from_fn(|row| joint[(row, column)] as f32))
    })
}

/// The weights and joints of a mesh as its records hold them.
pub(super) struct PoseHeld {
    weights: Vec<f32>,
    joints: Vec<Mat4d>,
}

impl PoseHeld {
    /// That of `mesh`, as its records will hold it.
    pub(super) fn by(mesh: &DrawnMesh) -> Self {
        let joints: Vec<Texel> = (mesh.skin.iter())
            .flat_map(|skin| joint_texels(&skin.joint_transforms))
            .collect();
        Self {
            weights: (mesh.blend_shapes.as_ref())
                .map_or_else(Vec::new, |shapes| shapes.weights.clone()),
            joints: joints_in(&joints),
        }
    }

    /// That of the mesh whose record begins at `record` of `records`.
    pub(super) fn of(records: &[Texel], record: usize) -> Option<Self> {
        let (weights, first_weight) = weights_named(records, record)?;
        let (joints, first_joint) = joints_named(records, record)?;
        let weight_texels = weights.div_ceil(WEIGHTS_PER_TEXEL);
        let held_weights = records.get(first_weight..first_weight + weight_texels)?;
        let held_joints = records.get(first_joint..first_joint + joints * TEXELS_PER_JOINT)?;
        Some(Self {
            weights: (held_weights.iter().flatten().copied())
                .take(weights)
                .collect(),
            joints: joints_in(held_joints),
        })
    }

    /// A number another pose of the mesh has another of, but for one chance in very many.
    pub(super) fn number(&self) -> u64 {
        let joints = (self.joints.iter()).flat_map(|joint| joint.0.map(|number| number as f32));
        // FNV-1a, a word at a time.
        (self.weights.iter().copied().chain(joints)).fold(0xcbf2_9ce4_8422_2325, |number, held| {
            (number ^ u64::from(held.to_bits())).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }
}

/// The transforms `texels` hold, as `joint_texels` writes them.
fn joints_in(texels: &[Texel]) -> Vec<Mat4d> {
    (texels.as_chunks::<TEXELS_PER_JOINT>().0.iter())
        .map(|columns| {
            Mat4d::from(std::array::from_fn::<_, 4, _>(|row| {
                let [x, y, z] = columns.map(|column| f64::from(column[row]));
                [x, y, z, if row == 3 { 1.0 } else { 0.0 }]
            }))
        })
        .collect()
}

/// How many weights the mesh whose record begins at `record` has, and the texel of the first.
fn weights_named(records: &[Texel], record: usize) -> Option<(usize, usize)> {
    let [_, _, count, first] = *records.get(record + TEXEL_OF_THE_BLEND_SHAPES)?;
    Some((count as usize, first as usize))
}

/// How many joints the mesh whose record begins at `record` has, and the texel of the first.
fn joints_named(records: &[Texel], record: usize) -> Option<(usize, usize)> {
    let [_, count, first, _] = *records.get(record + TEXEL_OF_THE_SKIN)?;
    Some((count as usize, first as usize))
}

/// Write `weights` and `joints`, where there are any, over those of the mesh whose record begins at
/// `record`; `None` where it has another number of them.
pub(super) fn write_the_pose(
    records: &mut [Texel],
    record: usize,
    weights: Option<&Vec<f32>>,
    joints: Option<&Vec<Mat4d>>,
) -> Option<()> {
    let (weight_count, first_weight) = weights_named(records, record)?;
    let (joint_count, first_joint) = joints_named(records, record)?;
    let mut write = |first: usize, texels: &mut dyn Iterator<Item = Texel>| {
        for (at, texel) in texels.enumerate() {
            *records.get_mut(first + at)? = texel;
        }
        Some(())
    };
    if let Some(weights) = weights {
        (weights.len() == weight_count).then_some(())?;
        write(first_weight, &mut weight_texels(weights))?;
    }
    if let Some(joints) = joints {
        (joints.len() == joint_count).then_some(())?;
        write(first_joint, &mut joint_texels(joints))?;
    }
    Some(())
}

/// What the box a mesh fills in any pose is found from, read from its corners once.
///
/// A corner lands at a mean of where each of its joints takes it, weighed by shares that sum to 1,
/// so it lies within the boxes those land in. The box found from these holds every corner and is a
/// little larger than the one they fill.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PosedCorners {
    /// The box the corners each joint moves fill before they are posed, by the joint's index among
    /// the mesh's, for those that move any.
    moved_by: Vec<(usize, Range3d)>,
    /// The box each blend shape's offsets of the corners fill.
    offsets: Vec<Range3d>,
}

impl PosedCorners {
    /// Of `mesh`, or `None` for one that is never posed.
    pub(super) fn of(mesh: &DrawnMesh) -> Option<Self> {
        if mesh.skin.is_none() && mesh.blend_shapes.is_none() {
            return None;
        }
        let points = || mesh.corner_points.iter().map(|&point| point as usize);
        let wide = |corner: &[f32; 3]| Vec3d::from(corner.map(f64::from));
        let mut moved_by = std::collections::BTreeMap::new();
        if let Some(skin) = &mesh.skin {
            for (point, position) in points().zip(mesh.positions.iter()) {
                let influences = (skin.joint_indices.get(point)).zip(skin.joint_weights.get(point));
                let Some((joints, weights)) = influences else {
                    continue;
                };
                for (&joint, _) in
                    (joints.iter().zip(weights)).filter(|(_, weight)| **weight != 0.0)
                {
                    (moved_by.entry(joint as usize))
                        .or_insert(Range3d::EMPTY)
                        .extend_by(wide(position));
                }
            }
        }
        let offsets = mesh.blend_shapes.as_ref().map_or_else(Vec::new, |shapes| {
            (shapes.offsets.chunks(shapes.point_count.max(1)))
                .map(|of_the_shape| {
                    let mut filled = Range3d::EMPTY;
                    for offset in points().filter_map(|point| of_the_shape.get(point)) {
                        filled.extend_by(wide(offset));
                    }
                    filled
                })
                .collect()
        });
        Some(Self {
            moved_by: moved_by.into_iter().collect(),
            offsets,
        })
    }

    /// The box that holds every corner in the pose `held`, `unposed` being the one they fill
    /// before it, in the space the mesh's transform places.
    pub(super) fn bounds(&self, unposed: &Range3d, held: &PoseHeld) -> Range3d {
        let (mut low, mut high) = ([0.0_f64; 3], [0.0_f64; 3]);
        for (offsets, &weight) in self.offsets.iter().zip(&held.weights) {
            if offsets.is_empty() || weight == 0.0 {
                continue;
            }
            let ends: [[f64; 3]; 2] = [offsets.min().into(), offsets.max().into()];
            for axis in 0..3 {
                let [one, other] = ends.map(|end| end[axis] * f64::from(weight));
                low[axis] += one.min(other);
                high[axis] += one.max(other);
            }
        }
        let moved_by_the_shapes = |filled: &Range3d| {
            Range3d::new(
                filled.min() + Vec3d::from(low),
                filled.max() + Vec3d::from(high),
            )
        };
        if unposed.is_empty() || self.moved_by.is_empty() || held.joints.is_empty() {
            return if unposed.is_empty() {
                *unposed
            } else {
                moved_by_the_shapes(unposed)
            };
        }
        // A corner of a joint past the mesh's follows its last, as in the vertex stage.
        let last = held.joints.len() - 1;
        self.moved_by
            .iter()
            .map(|(joint, filled)| {
                moved_by_the_shapes(filled).transformed(held.joints[(*joint).min(last)])
            })
            .fold(Range3d::EMPTY, |all, filled| all.union(filled))
    }
}
