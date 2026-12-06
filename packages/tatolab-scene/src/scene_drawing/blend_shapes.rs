// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mesh's UsdSkel blend shapes: the offsets each moves the mesh's points by, from the
//! `BlendShape` prims its `skel:blendShapeTargets` binds, and the weight each is drawn at.
//!
//! A blend shape's weight is the number of the nearest `blendShape:<name>` attribute on the
//! mesh or a prim above it, which is where a glTF node holds its targets' weights and where a
//! wire drives one; else the `blendShape:<name>` attribute of the `SkelAnimation` its skeleton
//! is animated by, then that animation's own `blendShapeWeights`; else 0.

use openusd::{gf, sdf, tf, usd};

use super::{ancestors_and_self, number_of};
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
    /// shape, in the order of `names`.
    pub offsets: Vec<[f32; 3]>,
    /// The offset each blend shape turns each point's normal by at a weight of 1, laid out as
    /// `offsets`.
    pub normal_offsets: Vec<[f32; 3]>,
    /// The weight each blend shape is drawn at, in the order of `names`.
    pub weights: Vec<f32>,
}

/// The blend shapes the mesh `prim`, of `point_count` points, binds, or `None` for a mesh that
/// binds none.
pub fn drawn_blend_shapes(
    stage: &usd::Stage,
    prim: &usd::Prim,
    point_count: usize,
) -> Result<Option<DrawnBlendShapes>, SceneRefusal> {
    let names: Vec<tf::Token> = prim
        .attribute("skel:blendShapes")
        .get()
        .ok()
        .flatten()
        .unwrap_or_default();
    if names.is_empty() {
        return Ok(None);
    }
    let targets = prim
        .relationship("skel:blendShapeTargets")
        .targets()
        .unwrap_or_default();
    let animation = animation_of(stage, prim.path())?;
    let mut shapes = DrawnBlendShapes {
        names: Vec::new(),
        point_count,
        offsets: Vec::new(),
        normal_offsets: Vec::new(),
        weights: Vec::new(),
    };
    for (name, target) in names.iter().zip(&targets) {
        let shape = stage.prim(target.clone()).map_err(SceneRefusal::stage)?;
        let offsets: Vec<gf::Vec3f> = shape
            .attribute("offsets")
            .get()
            .ok()
            .flatten()
            .unwrap_or_default();
        if offsets.is_empty() {
            continue;
        }
        let normal_offsets: Vec<gf::Vec3f> = shape
            .attribute("normalOffsets")
            .get()
            .ok()
            .flatten()
            .unwrap_or_default();
        let point_indices: Option<Vec<i32>> = shape.attribute("pointIndices").get().ok().flatten();
        shapes
            .offsets
            .extend(per_point(&offsets, point_indices.as_deref(), point_count));
        shapes.normal_offsets.extend(per_point(
            &normal_offsets,
            point_indices.as_deref(),
            point_count,
        ));
        shapes
            .weights
            .push(weight_of(stage, prim.path(), animation.as_ref(), name.as_str())? as f32);
        shapes.names.push(name.as_str().to_owned());
    }
    Ok((!shapes.names.is_empty()).then_some(shapes))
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

/// The `SkelAnimation` prim animating the skeleton the mesh at `path` is bound to: the
/// `skel:animationSource` of that skeleton, or of the mesh or a prim above it.
fn animation_of(stage: &usd::Stage, path: &sdf::Path) -> Result<Option<usd::Prim>, SceneRefusal> {
    let first_target = |prim: &usd::Prim, relationship: &str| {
        prim.relationship(relationship)
            .targets()
            .ok()
            .and_then(|targets| targets.into_iter().next())
    };
    let mut holders = Vec::new();
    for at in ancestors_and_self(path) {
        let prim = stage.prim(at).map_err(SceneRefusal::stage)?;
        if let Some(skeleton) = first_target(&prim, "skel:skeleton") {
            holders.push(stage.prim(skeleton).map_err(SceneRefusal::stage)?);
        }
        holders.push(prim);
    }
    for holder in holders {
        if let Some(animation) = first_target(&holder, "skel:animationSource") {
            return Ok(Some(stage.prim(animation).map_err(SceneRefusal::stage)?));
        }
    }
    Ok(None)
}

/// The weight the blend shape `name` of the mesh at `path` is drawn at.
fn weight_of(
    stage: &usd::Stage,
    path: &sdf::Path,
    animation: Option<&usd::Prim>,
    name: &str,
) -> Result<f64, SceneRefusal> {
    let attribute = format!("{BLEND_SHAPE_WEIGHT_NAMESPACE}:{name}");
    for at in ancestors_and_self(path) {
        let prim = stage.prim(at).map_err(SceneRefusal::stage)?;
        if let Some(weight) = number_of(&prim.attribute(attribute.as_str())) {
            return Ok(weight);
        }
    }
    let Some(animation) = animation else {
        return Ok(0.0);
    };
    if let Some(weight) = number_of(&animation.attribute(attribute.as_str())) {
        return Ok(weight);
    }
    Ok(animation_weights(animation)
        .into_iter()
        .find_map(|(shape, weight)| (shape == name).then_some(f64::from(weight)))
        .unwrap_or(0.0))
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
    let names: Vec<tf::Token> = animation
        .attribute("blendShapes")
        .get()
        .ok()
        .flatten()
        .unwrap_or_default();
    let weights: Vec<f32> = animation
        .attribute("blendShapeWeights")
        .get()
        .ok()
        .flatten()
        .unwrap_or_default();
    names
        .iter()
        .zip(weights)
        .map(|(name, weight)| (name.as_str().to_owned(), weight))
        .collect()
}
