// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How the skeletons and blend shapes a wire or an animation moves stand now: what of them stays is
//! read from the stage once, and what moves for each picture, an animation's from what it is
//! played to.

use std::collections::{HashMap, HashSet};

use openusd::gf::Mat4d;
use openusd::{sdf, tf, usd, vt};

use super::played_animation::{ANIMATED_BY_A_SKEL_ANIMATION, SKEL_ANIMATION, ValuePlayed};
use crate::gltf_scene_layer::BLEND_SHAPE_WEIGHT_NAMESPACE;
use crate::scene_drawing::blend_shapes::{ANIMATED_WEIGHTS, WeightSaid, WeightsSaid};
use crate::scene_drawing::skinning::{
    AnimatedJoints, BoundJoints, JOINTS_ANIMATED_BY, SkeletonRead,
};
use crate::scene_drawing::{BoundGeometry, JOINT_POSE_NAMESPACE};
use crate::scene_refusal::SceneRefusal;

/// Whether `attribute` is in `namespace`.
fn is_in(namespace: &str, attribute: &str) -> bool {
    (attribute.strip_prefix(namespace)).is_some_and(|rest| rest.starts_with(':'))
}

/// Whether `attribute` can pose a skeleton or weigh a blend shape.
pub(super) fn can_pose(attribute: &str) -> bool {
    is_in(JOINT_POSE_NAMESPACE, attribute)
        || is_in(BLEND_SHAPE_WEIGHT_NAMESPACE, attribute)
        || ANIMATED_BY_A_SKEL_ANIMATION.contains(&attribute)
}

/// Whether `attribute` of `prim` does nothing but pose a skeleton or weigh blend shapes.
pub(super) fn only_poses(prim: &usd::Prim, attribute: &str) -> Result<bool, SceneRefusal> {
    if is_in(BLEND_SHAPE_WEIGHT_NAMESPACE, attribute) {
        return Ok(true);
    }
    let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
    Ok(match type_name.as_ref().map(tf::Token::as_str) {
        Some("Skeleton") => is_in(JOINT_POSE_NAMESPACE, attribute),
        Some(SKEL_ANIMATION) => ANIMATED_BY_A_SKEL_ANIMATION.contains(&attribute),
        _ => false,
    })
}

/// What moves: the attributes of each prim, by its path, and what an animation plays of them.
pub(super) struct WhatMoves<'a> {
    pub(super) moved: &'a HashMap<String, Vec<String>>,
    pub(super) played: &'a HashMap<(&'a str, &'a str), &'a ValuePlayed>,
}

impl WhatMoves<'_> {
    fn holds(&self, prim: &usd::Prim, attribute: &str) -> bool {
        (self.moved.get(prim.path().as_str()))
            .is_some_and(|names| names.iter().any(|of| of == attribute))
    }
}

/// An attribute's value.
pub(super) enum ValueRead {
    /// It does not move.
    Held(Option<vt::Value>),
    /// What an animation has played it to, else what the stage says.
    Moves {
        attribute: usd::Attribute,
        played: Option<ValuePlayed>,
    },
}

impl ValueRead {
    pub(super) fn of(
        prim: &usd::Prim,
        name: &str,
        what_moves: &WhatMoves,
    ) -> Result<Self, SceneRefusal> {
        let attribute = prim.attribute(name);
        Ok(if what_moves.holds(prim, name) {
            let played = what_moves.played.get(&(prim.path().as_str(), name));
            Self::Moves {
                attribute,
                played: played.map(|played| ValuePlayed::clone(played)),
            }
        } else {
            Self::Held(attribute.get().map_err(SceneRefusal::stage)?)
        })
    }

    pub(super) fn now(&self) -> Result<Option<vt::Value>, SceneRefusal> {
        match self {
            Self::Held(value) => Ok(value.clone()),
            Self::Moves { attribute, played } => {
                match played.as_ref().and_then(|played| played.borrow().clone()) {
                    Some(value) => Ok(Some(value)),
                    None => attribute.get().map_err(SceneRefusal::stage),
                }
            }
        }
    }
}

/// The skeletons and the meshes' blend shapes that move.
pub(super) struct MovedPoses {
    skeletons: Vec<MovedSkeleton>,
    weighed: Vec<WeighedMesh>,
}

struct MovedSkeleton {
    read: SkeletonRead,
    /// What poses each joint over all else and does not move.
    held: Vec<Option<Mat4d>>,
    /// The joints a wire poses, by their index.
    wired: Vec<(usize, ValueRead)>,
    /// What its animation holds of `JOINTS_ANIMATED_BY`.
    animated: Option<[ValueRead; 3]>,
    /// Each mesh it moves, by its path.
    meshes: Vec<(String, BoundJoints)>,
}

/// A mesh with blend shapes, by its path, and what weighs each.
struct WeighedMesh {
    path: String,
    weights: Vec<WeightRead>,
    /// Its animation's weights, where any of `weights` is one of them.
    animated: Option<ValueRead>,
}

enum WeightRead {
    Said(ValueRead),
    ByTheAnimation(usize),
    Nowhere,
}

impl MovedPoses {
    /// Those `what_moves` poses or weighs, of the meshes `bound` holds.
    pub(super) fn of(
        stage: &usd::Stage,
        bound: &BoundGeometry,
        what_moves: &WhatMoves,
    ) -> Result<Self, SceneRefusal> {
        let any =
            |can: &dyn Fn(&str) -> bool| what_moves.moved.values().flatten().any(|of| can(of));
        let mut poses = Self {
            skeletons: Vec::new(),
            weighed: Vec::new(),
        };
        if any(&|name| is_in(JOINT_POSE_NAMESPACE, name) || JOINTS_ANIMATED_BY.contains(&name)) {
            let mut skinned: HashMap<&str, Vec<&str>> = HashMap::new();
            for (mesh, skeleton) in bound.skinned_meshes() {
                skinned.entry(skeleton).or_default().push(mesh);
            }
            for (skeleton, meshes) in skinned {
                poses
                    .skeletons
                    .extend(MovedSkeleton::of(stage, skeleton, &meshes, what_moves)?);
            }
        }
        if any(&|name| is_in(BLEND_SHAPE_WEIGHT_NAMESPACE, name) || name == ANIMATED_WEIGHTS) {
            for (mesh, shapes) in bound.meshes_with_blend_shapes() {
                poses
                    .weighed
                    .extend(WeighedMesh::of(stage, mesh, shapes, what_moves)?);
            }
        }
        Ok(poses)
    }

    /// The transform each joint of each skinned mesh whose skeleton moves takes its points by
    /// now, by the mesh's path.
    pub(super) fn joints(&self) -> Result<HashMap<String, Vec<Mat4d>>, SceneRefusal> {
        let mut joints = HashMap::new();
        for skeleton in &self.skeletons {
            let posed = skeleton.posed()?;
            for (mesh, bound) in &skeleton.meshes {
                joints.insert(mesh.clone(), bound.transforms(&posed));
            }
        }
        Ok(joints)
    }

    /// The weight of each blend shape of each mesh with any that moves now, by the mesh's path.
    pub(super) fn weights(&self) -> Result<HashMap<String, Vec<f32>>, SceneRefusal> {
        (self.weighed.iter())
            .map(|mesh| Ok((mesh.path.clone(), mesh.weights()?)))
            .collect()
    }
}

fn prim_at(stage: &usd::Stage, path: &str) -> Result<usd::Prim, SceneRefusal> {
    let path = sdf::Path::new(path).map_err(SceneRefusal::stage)?;
    stage.prim(path).map_err(SceneRefusal::stage)
}

impl MovedSkeleton {
    /// The skeleton at `path`, which moves `meshes`, or `None` where nothing poses it anew.
    fn of(
        stage: &usd::Stage,
        path: &str,
        meshes: &[&str],
        what_moves: &WhatMoves,
    ) -> Result<Option<Self>, SceneRefusal> {
        let skeleton = prim_at(stage, path)?;
        let read = SkeletonRead::of(stage, &skeleton)?;
        let is_animated = (read.animation.as_ref()).is_some_and(|animation| {
            (JOINTS_ANIMATED_BY.iter()).any(|name| what_moves.holds(animation, name))
        });
        let moving: HashSet<usize> = (read.pose_attributes().enumerate())
            .filter(|(_, name)| what_moves.holds(&skeleton, name))
            .map(|(index, _)| index)
            .collect();
        if !is_animated && moving.is_empty() {
            return Ok(None);
        }
        let (mut held, mut wired) = (Vec::new(), Vec::new());
        for (index, name) in read.pose_attributes().enumerate() {
            held.push(if moving.contains(&index) {
                wired.push((index, ValueRead::of(&skeleton, &name, what_moves)?));
                None
            } else {
                let attribute = skeleton.attribute(name.as_str());
                attribute.get().map_err(SceneRefusal::stage)?
            });
        }
        let animated = match &read.animation {
            Some(animation) => {
                let [translations, rotations, scales] =
                    JOINTS_ANIMATED_BY.map(|name| ValueRead::of(animation, name, what_moves));
                Some([translations?, rotations?, scales?])
            }
            None => None,
        };
        let meshes = (meshes.iter())
            .map(|mesh| {
                Ok((
                    (*mesh).to_owned(),
                    BoundJoints::of(&prim_at(stage, mesh)?, &read),
                ))
            })
            .collect::<Result<_, SceneRefusal>>()?;
        Ok(Some(Self {
            read,
            held,
            wired,
            animated,
            meshes,
        }))
    }

    /// Where each joint stands now, in the skeleton's space.
    fn posed(&self) -> Result<Vec<Mat4d>, SceneRefusal> {
        let mut posed_over_all_else = self.held.clone();
        for (index, value) in &self.wired {
            posed_over_all_else[*index] =
                (value.now()?).and_then(|value| Mat4d::try_from(value).ok());
        }
        let animated = match &self.animated {
            Some([translations, rotations, scales]) => {
                AnimatedJoints::of([translations.now()?, rotations.now()?, scales.now()?])
            }
            None => AnimatedJoints::default(),
        };
        let locals = self.read.locals(&posed_over_all_else, &animated);
        Ok(self.read.posed(&locals))
    }
}

/// `value` as one number, authored as a double or a float.
pub(super) fn number_in(value: vt::Value) -> Option<f32> {
    match value {
        vt::Value::Double(double) => Some(double as f32),
        vt::Value::Float(float) => Some(float),
        _ => None,
    }
}

impl WeighedMesh {
    /// The mesh at `path` with its blend shapes `names`, or `None` where none is weighed anew.
    fn of(
        stage: &usd::Stage,
        path: &str,
        names: &[String],
        what_moves: &WhatMoves,
    ) -> Result<Option<Self>, SceneRefusal> {
        let said = WeightsSaid::of(stage, &prim_at(stage, path)?, names)?;
        let mut moves = false;
        let mut weights = Vec::with_capacity(names.len());
        for weight in &said.of_each {
            weights.push(match weight {
                WeightSaid::ByAttribute(holder, name) => {
                    moves |= what_moves.holds(holder, name);
                    WeightRead::Said(ValueRead::of(holder, name, what_moves)?)
                }
                WeightSaid::ByTheAnimation(at) => WeightRead::ByTheAnimation(*at),
                WeightSaid::Nowhere => WeightRead::Nowhere,
            });
        }
        let by_the_animation =
            (weights.iter()).any(|weight| matches!(weight, WeightRead::ByTheAnimation(_)));
        let animation = said.animation.filter(|_| by_the_animation);
        moves |= (animation.as_ref())
            .is_some_and(|animation| what_moves.holds(animation, ANIMATED_WEIGHTS));
        let animated = (animation.as_ref())
            .map(|animation| ValueRead::of(animation, ANIMATED_WEIGHTS, what_moves))
            .transpose()?;
        Ok(moves.then(|| Self {
            path: path.to_owned(),
            weights,
            animated,
        }))
    }

    fn weights(&self) -> Result<Vec<f32>, SceneRefusal> {
        let animated = match &self.animated {
            Some(animated) => animated.now()?,
            None => None,
        };
        let animated: Vec<f32> = animated
            .and_then(|value| Vec::try_from(value).ok())
            .unwrap_or_default();
        (self.weights.iter())
            .map(|weight| {
                Ok(match weight {
                    WeightRead::Said(value) => value.now()?.and_then(number_in),
                    WeightRead::ByTheAnimation(at) => animated.get(*at).copied(),
                    WeightRead::Nowhere => None,
                }
                .unwrap_or(0.0))
            })
            .collect()
    }
}
