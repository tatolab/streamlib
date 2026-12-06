// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mesh's UsdSkel skinning: the joints of the `Skeleton` its `skel:skeleton` binds, each
//! moving the points its `primvars:skel:jointIndices` and `primvars:skel:jointWeights` give it
//! by the transform taking the mesh from where it was bound to where the joint is posed.
//!
//! A joint is posed by its rest transform, relative to the nearest joint above it in the
//! skeleton's joint paths, unless the skeleton's `joint:<path>` attribute drives it, the path
//! with `:` for `/`, which is where a wire poses it. The skinned mesh lands in the space of its
//! skeleton, so it is placed by the skeleton's transform, not its own.

use openusd::gf::Mat4d;
use openusd::{tf, usd, vt};

use super::world_transform;
use crate::scene_refusal::SceneRefusal;

/// The namespace of the attribute of a skeleton that poses one of its joints, and a wire
/// drives: `joint:Armature:Hips` for the joint `Armature/Hips`.
pub const JOINT_POSE_NAMESPACE: &str = "joint";

/// How many joints move each point as the GPU draws it: the four that weigh it most.
pub const INFLUENCES_PER_POINT: usize = 4;

/// A mesh's skinning.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnSkin {
    /// The joints that move each point, by their index in `joint_transforms`.
    pub joint_indices: Vec<[u32; INFLUENCES_PER_POINT]>,
    /// How much each joint `joint_indices` names moves each point, summing to 1.
    pub joint_weights: Vec<[f32; INFLUENCES_PER_POINT]>,
    /// The transform each joint takes a point of the mesh by, from where the mesh was bound to
    /// where the joint is posed in the skeleton's space, in the order the mesh's joint indices
    /// name them.
    pub joint_transforms: Vec<Mat4d>,
}

/// The attribute of a skeleton that poses its joint `joint`.
pub fn joint_pose_attribute(joint: &str) -> String {
    format!("{JOINT_POSE_NAMESPACE}:{}", joint.replace('/', ":"))
}

/// The skinning of the mesh `prim`, of `point_count` points, and the transform of the skeleton
/// it lands in, or `None` for a mesh bound to no skeleton or given no joints.
pub fn drawn_skin(
    stage: &usd::Stage,
    prim: &usd::Prim,
    point_count: usize,
) -> Result<Option<(DrawnSkin, Mat4d)>, SceneRefusal> {
    let Some(skeleton_path) = prim
        .relationship("skel:skeleton")
        .targets()
        .ok()
        .and_then(|targets| targets.into_iter().next())
    else {
        return Ok(None);
    };
    let indices_attribute = prim.attribute("primvars:skel:jointIndices");
    let indices: Vec<i32> = indices_attribute.get().ok().flatten().unwrap_or_default();
    let weights: Vec<f32> = prim
        .attribute("primvars:skel:jointWeights")
        .get()
        .ok()
        .flatten()
        .unwrap_or_default();
    if indices.is_empty() || indices.len() != weights.len() {
        return Ok(None);
    }
    let element_size = element_size_of(&indices_attribute)?;
    // A rigidly bound mesh gives one set of joints for every point.
    let constant = indices.len() == element_size;
    let skeleton = stage
        .prim(skeleton_path.clone())
        .map_err(SceneRefusal::stage)?;
    let joints = SkeletonPose::of(&skeleton)?;
    let geom_bind: Mat4d = prim
        .attribute("primvars:skel:geomBindTransform")
        .get()
        .ok()
        .flatten()
        .unwrap_or(Mat4d::IDENTITY);
    // The mesh names its joints in its own order where it lists them, else the skeleton's.
    let mesh_joints: Option<Vec<tf::Token>> = prim.attribute("skel:joints").get().ok().flatten();
    let joint_transforms: Vec<Mat4d> = match mesh_joints {
        Some(names) if !names.is_empty() => names
            .iter()
            .map(|name| {
                joints
                    .index_of(name.as_str())
                    .map_or(Mat4d::IDENTITY, |index| geom_bind * joints.skinning(index))
            })
            .collect(),
        _ => (0..joints.names.len())
            .map(|index| geom_bind * joints.skinning(index))
            .collect(),
    };
    let mut skin = DrawnSkin {
        joint_indices: Vec::with_capacity(point_count),
        joint_weights: Vec::with_capacity(point_count),
        joint_transforms,
    };
    for point in 0..point_count {
        let first = if constant { 0 } else { point * element_size };
        let influences = indices
            .get(first..first + element_size)
            .zip(weights.get(first..first + element_size));
        let (point_indices, point_weights) = influences.unwrap_or_default();
        let (joint_indices, joint_weights) =
            heaviest_influences(point_indices, point_weights, skin.joint_transforms.len());
        skin.joint_indices.push(joint_indices);
        skin.joint_weights.push(joint_weights);
    }
    Ok(Some((skin, world_transform(stage, &skeleton_path)?)))
}

/// The `elementSize` of a per-point primvar: how many values each point takes, 1 where it is
/// not authored.
fn element_size_of(attribute: &usd::Attribute) -> Result<usize, SceneRefusal> {
    let size: Option<vt::Value> = attribute
        .metadata("elementSize")
        .map_err(SceneRefusal::stage)?;
    Ok(size
        .and_then(|value| i32::try_from(value).ok())
        .and_then(|size| usize::try_from(size).ok())
        .filter(|&size| size > 0)
        .unwrap_or(1))
}

/// The `INFLUENCES_PER_POINT` joints of `indices` that `weights` weighs most, of `joint_count`
/// joints, their weights scaled to sum to 1: a point no joint weighs follows the first joint
/// wholly.
fn heaviest_influences(
    indices: &[i32],
    weights: &[f32],
    joint_count: usize,
) -> ([u32; INFLUENCES_PER_POINT], [f32; INFLUENCES_PER_POINT]) {
    let mut influences: Vec<(u32, f32)> = indices
        .iter()
        .zip(weights)
        .filter_map(|(&index, &weight)| {
            let index = u32::try_from(index).ok()?;
            ((index as usize) < joint_count && weight > 0.0).then_some((index, weight))
        })
        .collect();
    influences.sort_by(|a, b| b.1.total_cmp(&a.1));
    influences.truncate(INFLUENCES_PER_POINT);
    let total: f32 = influences.iter().map(|(_, weight)| weight).sum();
    if total <= 0.0 {
        let mut weights = [0.0; INFLUENCES_PER_POINT];
        weights[0] = 1.0;
        return ([0; INFLUENCES_PER_POINT], weights);
    }
    let mut joint_indices = [0; INFLUENCES_PER_POINT];
    let mut joint_weights = [0.0; INFLUENCES_PER_POINT];
    for (slot, (index, weight)) in influences.into_iter().enumerate() {
        joint_indices[slot] = index;
        joint_weights[slot] = weight / total;
    }
    (joint_indices, joint_weights)
}

/// A skeleton's joints as they are posed: each joint's bind transform and the transform it is
/// posed to, both in the skeleton's space, and the one it is posed by relative to its parent.
struct SkeletonPose {
    names: Vec<String>,
    binds: Vec<Mat4d>,
    /// Each joint's transform relative to its parent's.
    locals: Vec<Mat4d>,
    posed: Vec<Mat4d>,
}

impl SkeletonPose {
    fn of(skeleton: &usd::Prim) -> Result<Self, SceneRefusal> {
        let names: Vec<String> = skeleton
            .attribute("joints")
            .get::<Vec<tf::Token>>()
            .ok()
            .flatten()
            .unwrap_or_default()
            .iter()
            .map(|name| name.as_str().to_owned())
            .collect();
        let matrices = |name: &str| -> Vec<Mat4d> {
            skeleton
                .attribute(name)
                .get()
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        let binds = matrices("bindTransforms");
        let rests = matrices("restTransforms");
        let parents: Vec<Option<usize>> = names
            .iter()
            .map(|name| {
                std::iter::successors(name.rsplit_once('/'), |(above, _)| above.rsplit_once('/'))
                    .find_map(|(above, _)| names.iter().position(|other| other == above))
            })
            .collect();
        let bind_of = |index: usize| binds.get(index).copied().unwrap_or(Mat4d::IDENTITY);
        let mut locals = Vec::with_capacity(names.len());
        for (index, name) in names.iter().enumerate() {
            let driven: Option<Mat4d> = skeleton
                .attribute(joint_pose_attribute(name).as_str())
                .get()
                .map_err(SceneRefusal::stage)?;
            // A skeleton with no rest transforms rests in its bind pose.
            let rest = rests
                .get(index)
                .copied()
                .unwrap_or_else(|| match parents[index] {
                    Some(parent) => bind_of(index) * bind_of(parent).inverse_or_max(),
                    None => bind_of(index),
                });
            locals.push(driven.unwrap_or(rest));
        }
        let mut posed = vec![None; names.len()];
        for index in 0..names.len() {
            posed_in_the_skeleton(index, &parents, &locals, &mut posed, &mut Vec::new());
        }
        Ok(Self {
            binds: (0..names.len()).map(bind_of).collect(),
            posed: posed
                .into_iter()
                .map(|joint| joint.unwrap_or(Mat4d::IDENTITY))
                .collect(),
            names,
            locals,
        })
    }

    fn index_of(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|joint| joint == name)
    }

    /// The transform the joint at `index` takes a point by, from where it was bound to where
    /// the joint is posed.
    fn skinning(&self, index: usize) -> Mat4d {
        self.binds[index].inverse_or_max() * self.posed[index]
    }
}

/// The transform `index`'s joint is posed to in the skeleton's space, `posed` holding each
/// joint's once worked out: its own transform, then its parent's. A joint whose parents lead
/// back to it, which `visiting` holds the joints on the way of, counts as having none.
fn posed_in_the_skeleton(
    index: usize,
    parents: &[Option<usize>],
    locals: &[Mat4d],
    posed: &mut [Option<Mat4d>],
    visiting: &mut Vec<usize>,
) -> Mat4d {
    if let Some(done) = posed[index] {
        return done;
    }
    visiting.push(index);
    let above = match parents[index] {
        Some(parent) if !visiting.contains(&parent) => {
            posed_in_the_skeleton(parent, parents, locals, posed, visiting)
        }
        _ => Mat4d::IDENTITY,
    };
    visiting.pop();
    let joint = locals[index] * above;
    posed[index] = Some(joint);
    joint
}

/// The transform each joint of the skeleton `skeleton` is posed by relative to its parent, by
/// the attribute that poses it, multiplying a row.
pub fn joint_poses_of(skeleton: &usd::Prim) -> Result<Vec<(String, Mat4d)>, SceneRefusal> {
    let pose = SkeletonPose::of(skeleton)?;
    Ok(pose
        .names
        .iter()
        .map(|name| joint_pose_attribute(name))
        .zip(pose.locals)
        .collect())
}
