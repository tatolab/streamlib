// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mesh's UsdSkel skinning: the joints of the `Skeleton` its `skel:skeleton` binds, each
//! moving the points its `primvars:skel:jointIndices` and `primvars:skel:jointWeights` give it
//! by the transform taking the mesh from where it was bound to where the joint is posed.
//!
//! A joint is posed by its rest transform, relative to the nearest joint above it in the
//! skeleton's joint paths, unless the skeleton's `joint:<path>` attribute drives it, the path
//! with `:` for `/`, which is where a wire poses it, or the `SkelAnimation` it is animated by
//! names the joint and holds a pose, as it does while the file's animation is played. The skinned mesh lands in the space of its
//! skeleton, so it is placed by the skeleton's transform, not its own.

use openusd::gf::Mat4d;
use std::collections::HashMap;
use std::sync::Arc;

use openusd::{gf, sdf, tf, usd, vt};

use super::blend_shapes::animation_of;
use super::{ancestors_and_self, array_of, first_target, value_of, world_transform};
use crate::scene_refusal::SceneRefusal;

/// The namespace of the attribute of a skeleton that poses one of its joints, and a wire
/// drives: `joint:Armature:Hips` for the joint `Armature/Hips`.
pub const JOINT_POSE_NAMESPACE: &str = "joint";

/// How many joints move each point as the GPU draws it: the four that weigh it most.
pub const INFLUENCES_PER_POINT: usize = 4;

/// A mesh's skinning.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnSkin {
    /// The path of the skeleton the mesh is bound to.
    pub skeleton: String,
    /// The joints that move each point, by their index in `joint_transforms`: the mesh's
    /// geometry, shared by every drawing of it.
    pub joint_indices: Arc<[[u32; INFLUENCES_PER_POINT]]>,
    /// How much each joint `joint_indices` names moves each point, summing to 1.
    pub joint_weights: Arc<[[f32; INFLUENCES_PER_POINT]]>,
    /// The transform each joint takes a point of the mesh by, from where the mesh was bound to
    /// where the joint is posed in the skeleton's space, in the order the mesh's joint indices
    /// name them.
    pub joint_transforms: Vec<Mat4d>,
}

/// The attribute of a skeleton that poses its joint `joint`.
pub fn joint_pose_attribute(joint: &str) -> String {
    format!("{JOINT_POSE_NAMESPACE}:{}", joint.replace('/', ":"))
}

/// The skinning of the mesh `prim`, of `point_count` points, with no joint transforms, or
/// `None` for a mesh bound to no skeleton or given no joints: what of it is the mesh's
/// geometry, which `pose_skin` poses.
pub fn bound_skin(prim: &usd::Prim, point_count: usize) -> Result<Option<DrawnSkin>, SceneRefusal> {
    let Some(skeleton) = first_target(prim, "skel:skeleton") else {
        return Ok(None);
    };
    let indices: Vec<i32> = array_of(prim, "primvars:skel:jointIndices");
    let weights: Vec<f32> = array_of(prim, "primvars:skel:jointWeights");
    if indices.is_empty() || indices.len() != weights.len() {
        return Ok(None);
    }
    let element_size = element_size_of(&prim.attribute("primvars:skel:jointIndices"))?;
    // A rigidly bound mesh gives one set of joints for every point.
    let constant = indices.len() == element_size;
    let mut joint_indices = Vec::with_capacity(point_count);
    let mut joint_weights = Vec::with_capacity(point_count);
    for point in 0..point_count {
        let first = if constant { 0 } else { point * element_size };
        let influences = indices
            .get(first..first + element_size)
            .zip(weights.get(first..first + element_size));
        let (point_indices, point_weights) = influences.unwrap_or_default();
        let (heaviest, their_weights) = heaviest_influences(point_indices, point_weights);
        joint_indices.push(heaviest);
        joint_weights.push(their_weights);
    }
    Ok(Some(DrawnSkin {
        skeleton: skeleton.to_string(),
        joint_indices: joint_indices.into(),
        joint_weights: joint_weights.into(),
        joint_transforms: Vec::new(),
    }))
}

/// Pose `skin`, the skinning of the mesh `prim`, by its skeleton's joints as they are posed,
/// returning the transform of the skeleton it lands in. A point naming a joint past the
/// mesh's joints follows its last one, as Scene Render's vertex stage reads it.
pub fn pose_skin(
    stage: &usd::Stage,
    prim: &usd::Prim,
    skin: &mut DrawnSkin,
) -> Result<Mat4d, SceneRefusal> {
    let skeleton_path = sdf::Path::new(&skin.skeleton).map_err(SceneRefusal::stage)?;
    let skeleton = stage
        .prim(skeleton_path.clone())
        .map_err(SceneRefusal::stage)?;
    let joints = posed_joints(stage, &skeleton)?;
    let geom_bind: Mat4d =
        value_of(prim, "primvars:skel:geomBindTransform").unwrap_or(Mat4d::IDENTITY);
    let skinning = |joint: &PosedJoint| geom_bind * joint.bind.inverse_or_max() * joint.posed;
    // The mesh names its joints in its own order where it lists them, else the skeleton's.
    let mesh_joints: Vec<tf::Token> = array_of(prim, "skel:joints");
    skin.joint_transforms = if mesh_joints.is_empty() {
        joints.iter().map(skinning).collect()
    } else {
        mesh_joints
            .iter()
            .map(|name| {
                joints
                    .iter()
                    .find(|joint| joint.name == name.as_str())
                    .map_or(Mat4d::IDENTITY, skinning)
            })
            .collect()
    };
    world_transform(stage, &skeleton_path)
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

/// The `INFLUENCES_PER_POINT` joints of `indices` that `weights` weighs most, their weights
/// scaled to sum to 1: a point no joint weighs follows the first joint wholly.
fn heaviest_influences(
    indices: &[i32],
    weights: &[f32],
) -> ([u32; INFLUENCES_PER_POINT], [f32; INFLUENCES_PER_POINT]) {
    let mut joint_indices = [0; INFLUENCES_PER_POINT];
    let mut joint_weights = [0.0f32; INFLUENCES_PER_POINT];
    for (&index, &weight) in indices.iter().zip(weights) {
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        if weight <= 0.0 {
            continue;
        }
        // Kept heaviest first: it takes the place of the first lighter one, which moves down.
        let Some(slot) = joint_weights.iter().position(|&kept| weight > kept) else {
            continue;
        };
        joint_indices.copy_within(slot..INFLUENCES_PER_POINT - 1, slot + 1);
        joint_weights.copy_within(slot..INFLUENCES_PER_POINT - 1, slot + 1);
        joint_indices[slot] = index;
        joint_weights[slot] = weight;
    }
    let total: f32 = joint_weights.iter().sum();
    if total <= 0.0 {
        joint_weights[0] = 1.0;
        return (joint_indices, joint_weights);
    }
    (joint_indices, joint_weights.map(|weight| weight / total))
}

/// One joint of a skeleton as it is posed: its path, the transform it was bound at and the one
/// it is posed to, both in the skeleton's space, and the one it is posed by relative to its
/// parent.
struct PosedJoint {
    name: String,
    bind: Mat4d,
    local: Mat4d,
    posed: Mat4d,
}

/// The transform the `SkelAnimation` the skeleton `skeleton` is animated by poses each joint it
/// names by, relative to its parent: none while it holds no pose for every one of them.
fn animated_joints(
    stage: &usd::Stage,
    skeleton: &usd::Prim,
) -> Result<HashMap<String, Mat4d>, SceneRefusal> {
    let holders = ancestors_and_self(skeleton.path())
        .map(|at| stage.prim(at).map_err(SceneRefusal::stage))
        .collect::<Result<Vec<_>, _>>()?;
    let Some(animation) = animation_of(stage, &holders)? else {
        return Ok(HashMap::new());
    };
    let names: Vec<tf::Token> = array_of(&animation, "joints");
    let translations: Vec<gf::Vec3f> = array_of(&animation, "translations");
    let rotations: Vec<gf::Quatf> = array_of(&animation, "rotations");
    let scales: Vec<gf::Vec3f> = value_of(&animation, "scales").unwrap_or_else(|| {
        let halves: Vec<gf::Vec3h> = array_of(&animation, "scales");
        halves
            .into_iter()
            .map(|scale| gf::Vec3f::from([scale.x, scale.y, scale.z].map(half::f16::to_f32)))
            .collect()
    });
    if [translations.len(), rotations.len(), scales.len()] != [names.len(); 3] {
        return Ok(HashMap::new());
    }
    Ok(names
        .iter()
        .zip(translations.iter().zip(rotations).zip(&scales))
        .map(|(name, ((translation, rotation), scale))| {
            let parts = |triple: &gf::Vec3f| [triple.x, triple.y, triple.z].map(f64::from);
            let posed = Mat4d::scale(parts(scale))
                * Mat4d::from_quat(rotation)
                * Mat4d::translation(parts(translation));
            (name.as_str().to_owned(), posed)
        })
        .collect())
}

/// The joints of the skeleton `skeleton` as they are posed, in the order it lists them.
fn posed_joints(stage: &usd::Stage, skeleton: &usd::Prim) -> Result<Vec<PosedJoint>, SceneRefusal> {
    let names: Vec<tf::Token> = array_of(skeleton, "joints");
    let binds: Vec<Mat4d> = array_of(skeleton, "bindTransforms");
    let rests: Vec<Mat4d> = array_of(skeleton, "restTransforms");
    // A joint's parent is the nearest joint its path lies under.
    let parents: Vec<Option<usize>> = names
        .iter()
        .map(|name| {
            std::iter::successors(name.as_str().rsplit_once('/'), |(above, _)| {
                above.rsplit_once('/')
            })
            .find_map(|(above, _)| names.iter().position(|other| other.as_str() == above))
        })
        .collect();
    let bind_of = |index: usize| binds.get(index).copied().unwrap_or(Mat4d::IDENTITY);
    let animated = animated_joints(stage, skeleton)?;
    let mut joints = Vec::with_capacity(names.len());
    for (index, name) in names.iter().enumerate() {
        let driven: Option<Mat4d> = skeleton
            .attribute(joint_pose_attribute(name.as_str()).as_str())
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
        let local = driven
            .or_else(|| animated.get(name.as_str()).copied())
            .unwrap_or(rest);
        joints.push(PosedJoint {
            name: name.as_str().to_owned(),
            bind: bind_of(index),
            local,
            posed: local,
        });
    }
    // A parent's path is shorter than its children's, so posing the joints shortest path first
    // poses each after its parent: by its own transform, then its parent's.
    let mut order: Vec<usize> = (0..joints.len()).collect();
    order.sort_by_key(|&index| joints[index].name.len());
    for index in order {
        if let Some(parent) = parents[index] {
            joints[index].posed = joints[index].local * joints[parent].posed;
        }
    }
    Ok(joints)
}

/// The transform each joint of the skeleton `skeleton` is posed by relative to its parent, by
/// the attribute that poses it, multiplying a row.
pub fn joint_poses_of(
    stage: &usd::Stage,
    skeleton: &usd::Prim,
) -> Result<Vec<(String, Mat4d)>, SceneRefusal> {
    Ok(posed_joints(stage, skeleton)?
        .into_iter()
        .map(|joint| (joint_pose_attribute(&joint.name), joint.local))
        .collect())
}
