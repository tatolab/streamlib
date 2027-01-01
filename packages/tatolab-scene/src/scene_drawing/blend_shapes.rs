// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mesh's UsdSkel blend shapes: the offsets each moves the mesh's points by, from the
//! `BlendShape` prims its `skel:blendShapeTargets` binds, and the weight each is drawn at.
//!
//! A blend shape's weight is the number of the nearest `blendShape:<name>` attribute on the
//! mesh or a prim above it, which is where a glTF node holds its targets' weights and where a
//! wire drives one; else the `blendShape:<name>` attribute of the `SkelAnimation` its skeleton
//! is animated by, then that animation's own `blendShapeWeights`; else 0.

use std::sync::Arc;

use openusd::{gf, tf, usd};

use super::{ancestors_and_self, array_of, first_target, number_of, value_of};
use crate::gltf_scene_layer::BLEND_SHAPE_WEIGHT_NAMESPACE;
use crate::scene_refusal::SceneRefusal;

/// A mesh's blend shapes, each moving every one of its points.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnBlendShapes {
    /// Each blend shape's name, as the mesh's `skel:blendShapes` names it.
    pub names: Vec<String>,
    /// How many points the mesh has.
    pub point_count: usize,
    /// The offset each blend shape moves each point by at a weight of 1, `point_count` to a
    /// shape, in the order of `names`: the mesh's geometry, shared by every drawing of it.
    pub offsets: Arc<[[f32; 3]]>,
    /// The offset each blend shape turns each point's normal by at a weight of 1, laid out as
    /// `offsets`.
    pub normal_offsets: Arc<[[f32; 3]]>,
    /// The weight each blend shape is drawn at, in the order of `names`.
    pub weights: Vec<f32>,
}

/// The blend shapes the mesh `prim`, of `point_count` points, binds, each weighed at nothing,
/// or `None` for a mesh that binds none: what of them is the mesh's geometry, which
/// `weigh_blend_shapes` weighs.
pub fn bound_blend_shapes(
    stage: &usd::Stage,
    prim: &usd::Prim,
    point_count: usize,
) -> Result<Option<DrawnBlendShapes>, SceneRefusal> {
    let names: Vec<tf::Token> = array_of(prim, "skel:blendShapes");
    if names.is_empty() {
        return Ok(None);
    }
    let targets = prim
        .relationship("skel:blendShapeTargets")
        .targets()
        .unwrap_or_default();
    let mut bound_names = Vec::new();
    let mut all_offsets = Vec::new();
    let mut all_normal_offsets = Vec::new();
    for (name, target) in names.iter().zip(&targets) {
        let shape = stage.prim(target.clone()).map_err(SceneRefusal::stage)?;
        let offsets: Vec<gf::Vec3f> = array_of(&shape, "offsets");
        if offsets.is_empty() {
            continue;
        }
        let normal_offsets: Vec<gf::Vec3f> = array_of(&shape, "normalOffsets");
        let point_indices: Option<Vec<i32>> = value_of(&shape, "pointIndices");
        all_offsets.extend(per_point(&offsets, point_indices.as_deref(), point_count));
        all_normal_offsets.extend(per_point(
            &normal_offsets,
            point_indices.as_deref(),
            point_count,
        ));
        bound_names.push(name.as_str().to_owned());
    }
    if bound_names.is_empty() {
        return Ok(None);
    }
    Ok(Some(DrawnBlendShapes {
        weights: vec![0.0; bound_names.len()],
        names: bound_names,
        point_count,
        offsets: all_offsets.into(),
        normal_offsets: all_normal_offsets.into(),
    }))
}

/// Weigh each of `shapes`, the blend shapes of the mesh `prim`, at the weight it is drawn at.
pub fn weigh_blend_shapes(
    stage: &usd::Stage,
    prim: &usd::Prim,
    shapes: &mut DrawnBlendShapes,
) -> Result<(), SceneRefusal> {
    let said = WeightsSaid::of(stage, prim, &shapes.names)?;
    let animated: Vec<f32> = (said.animation.as_ref())
        .map(|animation| array_of(animation, ANIMATED_WEIGHTS))
        .unwrap_or_default();
    shapes.weights = (said.of_each.iter())
        .map(|weight| match weight {
            WeightSaid::ByAttribute(holder, name) => {
                number_of(&holder.attribute(name.as_str())).unwrap_or(0.0) as f32
            }
            WeightSaid::ByTheAnimation(at) => animated.get(*at).copied().unwrap_or(0.0),
            WeightSaid::Nowhere => 0.0,
        })
        .collect();
    Ok(())
}

/// The attribute of a `SkelAnimation` that weighs the blend shapes its `blendShapes` names.
pub(crate) const ANIMATED_WEIGHTS: &str = "blendShapeWeights";

/// What says the weight a blend shape of a mesh is drawn at.
pub(crate) enum WeightSaid {
    /// This attribute of this prim.
    ByAttribute(usd::Prim, String),
    /// The mesh's animation's `blendShapeWeights`, at this index.
    ByTheAnimation(usize),
    Nowhere,
}

/// What says the weight of each of a mesh's blend shapes, and the `SkelAnimation` its skeleton is
/// animated by, if any.
pub(crate) struct WeightsSaid {
    pub(crate) of_each: Vec<WeightSaid>,
    pub(crate) animation: Option<usd::Prim>,
}

impl WeightsSaid {
    /// What says those of the blend shapes `names` of the mesh `prim`.
    pub(crate) fn of(
        stage: &usd::Stage,
        prim: &usd::Prim,
        names: &[String],
    ) -> Result<Self, SceneRefusal> {
        // The mesh and each prim above it, nearest first.
        let holders = ancestors_and_self(prim.path())
            .map(|at| stage.prim(at).map_err(SceneRefusal::stage))
            .collect::<Result<Vec<_>, _>>()?;
        let animation = animation_of(stage, &holders)?;
        let animated: Vec<tf::Token> = (animation.as_ref())
            .map(|animation| array_of(animation, "blendShapes"))
            .unwrap_or_default();
        let of_each = (names.iter())
            .map(|name| {
                let attribute = format!("{BLEND_SHAPE_WEIGHT_NAMESPACE}:{name}");
                let holds_it = |holder: &&usd::Prim| {
                    number_of(&holder.attribute(attribute.as_str())).is_some()
                };
                let holder = holders.iter().chain(&animation).find(holds_it).cloned();
                let in_the_animation = || animated.iter().position(|shape| shape == name.as_str());
                match holder {
                    Some(holder) => WeightSaid::ByAttribute(holder, attribute),
                    None => {
                        in_the_animation().map_or(WeightSaid::Nowhere, WeightSaid::ByTheAnimation)
                    }
                }
            })
            .collect();
        Ok(Self { of_each, animation })
    }
}

/// `offsets`, one for each of `point_count` points: the point `point_indices` names for each
/// where it names them, else each point in order, and zero for a point given none.
fn per_point(
    offsets: &[gf::Vec3f],
    point_indices: Option<&[i32]>,
    point_count: usize,
) -> Vec<[f32; 3]> {
    let mut per_point = vec![[0.0; 3]; point_count];
    for (index, offset) in offsets.iter().enumerate() {
        let point = match point_indices {
            Some(indices) => indices
                .get(index)
                .and_then(|&point| usize::try_from(point).ok()),
            None => Some(index),
        };
        if let Some(slot) = point.and_then(|point| per_point.get_mut(point)) {
            *slot = [offset.x, offset.y, offset.z];
        }
    }
    per_point
}

/// The `SkelAnimation` prim animating the skeleton a mesh is bound to, `holders` being the
/// mesh and each prim above it, nearest first: the `skel:animationSource` of that skeleton, or
/// of the mesh or a prim above it.
pub(super) fn animation_of(
    stage: &usd::Stage,
    holders: &[usd::Prim],
) -> Result<Option<usd::Prim>, SceneRefusal> {
    for holder in holders {
        if let Some(skeleton) = first_target(holder, "skel:skeleton") {
            let skeleton = stage.prim(skeleton).map_err(SceneRefusal::stage)?;
            if let Some(animation) = first_target(&skeleton, "skel:animationSource") {
                return Ok(Some(stage.prim(animation).map_err(SceneRefusal::stage)?));
            }
        }
        if let Some(animation) = first_target(holder, "skel:animationSource") {
            return Ok(Some(stage.prim(animation).map_err(SceneRefusal::stage)?));
        }
    }
    Ok(None)
}

/// The blend shape weights `prim` holds, by name: each its `blendShape:<name>` attributes give,
/// and, for a `SkelAnimation`, each its `blendShapeWeights` give that no such attribute does.
pub fn blend_shape_weights_of(prim: &usd::Prim) -> Result<Vec<(String, f64)>, SceneRefusal> {
    let mut weights: Vec<(String, f64)> = animation_weights(prim)
        .into_iter()
        .map(|(name, weight)| (name, f64::from(weight)))
        .collect();
    let namespace = format!("{BLEND_SHAPE_WEIGHT_NAMESPACE}:");
    for attribute in prim
        .attributes_in_namespace(&namespace)
        .map_err(SceneRefusal::stage)?
    {
        let (Some(name), Some(weight)) = (
            attribute.name().strip_prefix(&namespace),
            number_of(&attribute),
        ) else {
            continue;
        };
        match weights.iter_mut().find(|(held, _)| held == name) {
            Some((_, held)) => *held = weight,
            None => weights.push((name.to_owned(), weight)),
        }
    }
    Ok(weights)
}

/// The weight `animation`'s `blendShapeWeights` gives each blend shape its `blendShapes` names.
fn animation_weights(animation: &usd::Prim) -> Vec<(String, f32)> {
    let names: Vec<tf::Token> = array_of(animation, "blendShapes");
    let weights: Vec<f32> = array_of(animation, ANIMATED_WEIGHTS);
    names
        .iter()
        .zip(weights)
        .map(|(name, weight)| (name.as_str().to_owned(), weight))
        .collect()
}
