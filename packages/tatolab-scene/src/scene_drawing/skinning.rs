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

use std::sync::Arc;

use openusd::gf::Mat4d;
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
    let read = SkeletonRead::of(stage, &skeleton)?;
    let locals = locals_now(&read, &skeleton)?;
    skin.joint_transforms = BoundJoints::of(prim, &read).transforms(&read.posed(&locals));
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

/// A skeleton as it was bound and rests, which stays while its joints move.
pub(crate) struct SkeletonRead {
    joints: Vec<JointRead>,
    /// The joints by their index, each after its parent.
    parents_first: Vec<usize>,
    /// The `SkelAnimation` it is animated by, if any.
    pub(crate) animation: Option<usd::Prim>,
    /// How many joints that names.
    animated_joints: usize,
}

struct JointRead {
    name: String,
    bind: Mat4d,
    /// The transform it rests at, relative to its parent.
    rest: Mat4d,
    parent: Option<usize>,
    /// Its place among the joints the animation names.
    animated_at: Option<usize>,
}

impl SkeletonRead {
    pub(crate) fn of(stage: &usd::Stage, skeleton: &usd::Prim) -> Result<Self, SceneRefusal> {
        let names: Vec<tf::Token> = array_of(skeleton, "joints");
        let binds: Vec<Mat4d> = array_of(skeleton, "bindTransforms");
        let rests: Vec<Mat4d> = array_of(skeleton, "restTransforms");
        let holders = ancestors_and_self(skeleton.path())
            .map(|at| stage.prim(at).map_err(SceneRefusal::stage))
            .collect::<Result<Vec<_>, _>>()?;
        let animation = animation_of(stage, &holders)?;
        let animated: Vec<tf::Token> = animation
            .as_ref()
            .map(|animation| array_of(animation, "joints"))
            .unwrap_or_default();
        let bind_of = |index: usize| binds.get(index).copied().unwrap_or(Mat4d::IDENTITY);
        let joints: Vec<JointRead> = names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                // A joint's parent is the nearest joint its path lies under.
                let parent = std::iter::successors(name.as_str().rsplit_once('/'), |(above, _)| {
                    above.rsplit_once('/')
                })
                .find_map(|(above, _)| names.iter().position(|other| other.as_str() == above));
                JointRead {
                    name: name.as_str().to_owned(),
                    bind: bind_of(index),
                    // A skeleton with no rest transforms rests in its bind pose.
                    rest: rests.get(index).copied().unwrap_or_else(|| match parent {
                        Some(parent) => bind_of(index) * bind_of(parent).inverse_or_max(),
                        None => bind_of(index),
                    }),
                    parent,
                    animated_at: animated.iter().rposition(|other| other == name),
                }
            })
            .collect();
        // A parent's path is shorter than its children's, so the shortest path goes first.
        let mut parents_first: Vec<usize> = (0..joints.len()).collect();
        parents_first.sort_by_key(|&index| joints[index].name.len());
        Ok(Self {
            joints,
            parents_first,
            animation,
            animated_joints: animated.len(),
        })
    }

    /// The attribute that poses each joint over all else, in the skeleton's order.
    pub(crate) fn pose_attributes(&self) -> impl Iterator<Item = String> {
        (self.joints.iter()).map(|joint| joint_pose_attribute(&joint.name))
    }

    /// The transform each joint is posed by relative to its parent: what `wired` holds for it,
    /// else what `animated` does, else its rest transform. An animation that holds no pose for
    /// every joint it names poses none.
    pub(crate) fn locals(&self, wired: &[Option<Mat4d>], animated: &AnimatedJoints) -> Vec<Mat4d> {
        let poses_them = animated.poses(self.animated_joints);
        (self.joints.iter().enumerate())
            .map(|(index, joint)| {
                let of_the_animation = || {
                    let at = joint.animated_at.filter(|_| poses_them)?;
                    Some(animated.local(at))
                };
                (wired.get(index).copied().flatten())
                    .or_else(of_the_animation)
                    .unwrap_or(joint.rest)
            })
            .collect()
    }

    /// Where `locals` pose each joint in the skeleton's space: by its own transform, then its
    /// parent's.
    pub(crate) fn posed(&self, locals: &[Mat4d]) -> Vec<Mat4d> {
        let mut posed = locals.to_vec();
        for &index in &self.parents_first {
            if let Some(parent) = self.joints[index].parent {
                posed[index] = locals[index] * posed[parent];
            }
        }
        posed
    }
}

/// The attributes of a `SkelAnimation` that pose the joints it names, in the order
/// [`AnimatedJoints::of`] takes their values.
pub(crate) const JOINTS_ANIMATED_BY: [&str; 3] = ["translations", "rotations", "scales"];

/// How a `SkelAnimation` poses each joint it names, relative to its parent.
#[derive(Default)]
pub(crate) struct AnimatedJoints {
    translations: Vec<gf::Vec3f>,
    rotations: Vec<gf::Quatf>,
    scales: Vec<gf::Vec3f>,
}

impl AnimatedJoints {
    /// By what each of [`JOINTS_ANIMATED_BY`] holds, a scale as floats or halves.
    pub(crate) fn of([translations, rotations, scales]: [Option<vt::Value>; 3]) -> Self {
        fn held<T: TryFrom<vt::Value>>(value: Option<vt::Value>) -> Option<T> {
            value.and_then(|value| T::try_from(value).ok())
        }
        Self {
            translations: held(translations).unwrap_or_default(),
            rotations: held(rotations).unwrap_or_default(),
            scales: held(scales.clone()).unwrap_or_else(|| {
                let halves: Vec<gf::Vec3h> = held(scales).unwrap_or_default();
                halves
                    .into_iter()
                    .map(|scale| {
                        gf::Vec3f::from([scale.x, scale.y, scale.z].map(half::f16::to_f32))
                    })
                    .collect()
            }),
        }
    }

    /// Whether it holds a pose for every one of `count` joints.
    fn poses(&self, count: usize) -> bool {
        [
            self.translations.len(),
            self.rotations.len(),
            self.scales.len(),
        ] == [count; 3]
    }

    fn local(&self, at: usize) -> Mat4d {
        let parts = |triple: &gf::Vec3f| [triple.x, triple.y, triple.z].map(f64::from);
        Mat4d::scale(parts(&self.scales[at]))
            * Mat4d::from_quat(self.rotations[at])
            * Mat4d::translation(parts(&self.translations[at]))
    }
}

/// The skeleton's joint each of a mesh's joints is, by its index, with the transform taking a
/// point of the mesh to the joint as it was bound; `None` for one the skeleton lacks.
pub(crate) struct BoundJoints(Vec<Option<(usize, Mat4d)>>);

impl BoundJoints {
    /// Those of the mesh `prim`, bound to `skeleton`.
    pub(crate) fn of(prim: &usd::Prim, skeleton: &SkeletonRead) -> Self {
        let geom_bind: Mat4d =
            value_of(prim, "primvars:skel:geomBindTransform").unwrap_or(Mat4d::IDENTITY);
        let bound = |index: usize| {
            let joint = &skeleton.joints[index];
            (index, geom_bind * joint.bind.inverse_or_max())
        };
        // The mesh names its joints in its own order where it lists them, else the skeleton's.
        let named: Vec<tf::Token> = array_of(prim, "skel:joints");
        Self(if named.is_empty() {
            (0..skeleton.joints.len()).map(bound).map(Some).collect()
        } else {
            let place = |name: &tf::Token| {
                (skeleton.joints.iter()).position(|joint| joint.name == name.as_str())
            };
            (named.iter()).map(|name| place(name).map(bound)).collect()
        })
    }

    /// The transform each of the mesh's joints takes a point of it by, where the skeleton's
    /// stand at `posed`.
    pub(crate) fn transforms(&self, posed: &[Mat4d]) -> Vec<Mat4d> {
        (self.0.iter())
            .map(|joint| joint.map_or(Mat4d::IDENTITY, |(index, bound)| bound * posed[index]))
            .collect()
    }
}

/// The transform the stage poses each joint of `read`, the skeleton `skeleton`, by relative to
/// its parent.
fn locals_now(read: &SkeletonRead, skeleton: &usd::Prim) -> Result<Vec<Mat4d>, SceneRefusal> {
    let wired = (read.pose_attributes())
        .map(|name| {
            let attribute = skeleton.attribute(name.as_str());
            attribute.get().map_err(SceneRefusal::stage)
        })
        .collect::<Result<Vec<Option<Mat4d>>, _>>()?;
    let animated = (read.animation.as_ref()).map_or_else(AnimatedJoints::default, |animation| {
        AnimatedJoints::of(JOINTS_ANIMATED_BY.map(|name| value_of(animation, name)))
    });
    Ok(read.locals(&wired, &animated))
}

/// The transform each joint of the skeleton `skeleton` is posed by relative to its parent, by
/// the attribute that poses it, multiplying a row.
pub fn joint_poses_of(
    stage: &usd::Stage,
    skeleton: &usd::Prim,
) -> Result<Vec<(String, Mat4d)>, SceneRefusal> {
    let read = SkeletonRead::of(stage, skeleton)?;
    let locals = locals_now(&read, skeleton)?;
    Ok(read.pose_attributes().zip(locals).collect())
}
