// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The transform a prim composes to: its own transform operations, in its `xformOpOrder`, over
//! its parents'. USD multiplies a row vector on the left, so a point `p` lands at `p * M`, a
//! prim's local matrix is its operations' matrices from the last listed to the first, and its
//! world matrix is its local matrix times its parent's.

use openusd::gf::Mat4d;
use openusd::{gf, sdf, tf, usd};

use super::face_filter::{face_anchor_world, is_face_anchor};
use super::{ancestors_and_self, number_at, triple_at, triple_of};
use crate::scene_refusal::SceneRefusal;

mod pivot_and_axes;
pub(crate) mod prim_pose;

pub use pivot_and_axes::PivotAndAxes;

/// The attribute that lists a prim's transform operations, in the order they apply.
pub(crate) const XFORM_OP_ORDER: &str = "xformOpOrder";

/// The namespace of a prim's transform operations, such as `xformOp:translate`.
pub(crate) const TRANSFORM_OPERATION_NAMESPACE: &str = "xformOp";

/// Whether `attribute` is one of a prim's transform operations, whose value places the prim
/// and everything under it and changes nothing else.
pub(crate) fn is_a_transform_operation(attribute: &str) -> bool {
    attribute
        .strip_prefix(TRANSFORM_OPERATION_NAMESPACE)
        .is_some_and(|rest| rest.starts_with(':'))
}

/// The entry of an `xformOpOrder` that drops every parent's transform.
pub(crate) const RESET_XFORM_STACK: &str = "!resetXformStack!";

/// The prefix of an entry of an `xformOpOrder` that applies the operation inverted.
pub(crate) const INVERTED_OPERATION: &str = "!invert!";

/// A rotation of `degrees` about the axis `axis` names.
fn rotation_about(axis: char, degrees: f64) -> Mat4d {
    let radians = degrees.to_radians();
    match axis {
        'X' => Mat4d::rotation_x(radians),
        'Y' => Mat4d::rotation_y(radians),
        _ => Mat4d::rotation_z(radians),
    }
}

/// The matrix of the transform operation `name` on `prim` at `time`, its default value where
/// `time` is `None`, or `None` for an operation the prim has no value for, which USD treats as
/// the identity.
fn operation_matrix(
    prim: &usd::Prim,
    name: &str,
    time: Option<usd::TimeCode>,
) -> Result<Option<Mat4d>, SceneRefusal> {
    let attribute = prim.attribute(name);
    // `xformOp:<kind>` or `xformOp:<kind>:<suffix>`.
    let kind = name
        .strip_prefix("xformOp:")
        .and_then(|rest| rest.split(':').next())
        .unwrap_or_default();
    Ok(match kind {
        "translate" => triple_at(&attribute, time).map(Mat4d::translation),
        "scale" => triple_at(&attribute, time).map(Mat4d::scale),
        "rotateX" | "rotateY" | "rotateZ" => {
            let axis = kind.chars().last().unwrap_or('Z');
            number_at(&attribute, time).map(|degrees| rotation_about(axis, degrees))
        }
        "rotateXYZ" | "rotateXZY" | "rotateYXZ" | "rotateYZX" | "rotateZXY" | "rotateZYX" => {
            triple_at(&attribute, time).map(|[x, y, z]| {
                // The letters name the order the rotations apply in, the first applying first.
                kind["rotate".len()..]
                    .chars()
                    .fold(Mat4d::IDENTITY, |matrix, axis| {
                        let degrees = match axis {
                            'X' => x,
                            'Y' => y,
                            _ => z,
                        };
                        matrix * rotation_about(axis, degrees)
                    })
            })
        }
        "orient" => match attribute.get_at::<gf::Quatd>(time) {
            Ok(Some(double)) => Some(Mat4d::from_quat(double)),
            _ => attribute
                .get_at::<gf::Quatf>(time)
                .map_err(SceneRefusal::stage)?
                .map(Mat4d::from_quat),
        },
        "transform" => attribute.get_at(time).map_err(SceneRefusal::stage)?,
        _ => None,
    })
}

/// `prim`'s `xformOpOrder`, empty where it lists none.
pub(crate) fn order_of(prim: &usd::Prim) -> Result<Vec<tf::Token>, SceneRefusal> {
    Ok(prim
        .attribute(XFORM_OP_ORDER)
        .get()
        .map_err(SceneRefusal::stage)?
        .unwrap_or_default())
}

/// `prim`'s own transform at `time`, and whether its `xformOpOrder` drops its parents'
/// transforms.
fn local_transform(
    prim: &usd::Prim,
    time: Option<usd::TimeCode>,
) -> Result<(Mat4d, bool), SceneRefusal> {
    local_transform_in_order(prim, &order_of(prim)?, time)
}

/// `prim`'s own transform at `time` from the operations `order` lists, and whether it drops its
/// parents' transforms. `time` is `None` for its default values.
pub(crate) fn local_transform_in_order(
    prim: &usd::Prim,
    order: &[tf::Token],
    time: Option<usd::TimeCode>,
) -> Result<(Mat4d, bool), SceneRefusal> {
    let mut resets = false;
    let mut local = Mat4d::IDENTITY;
    // The last listed applies to a point first, so each operation goes on the left of those
    // listed before it.
    for entry in order.iter().map(tf::Token::as_str) {
        if entry == RESET_XFORM_STACK {
            resets = true;
            local = Mat4d::IDENTITY;
            continue;
        }
        let (name, invert) = match entry.strip_prefix(INVERTED_OPERATION) {
            Some(name) => (name, true),
            None => (entry, false),
        };
        let Some(matrix) = operation_matrix(prim, name, time)? else {
            continue;
        };
        let matrix = if invert {
            matrix.inverse_above(0.0).unwrap_or(Mat4d::IDENTITY)
        } else {
            matrix
        };
        local = matrix * local;
    }
    Ok((local, resets))
}

/// The matrix the prim at `path` composes to through every ancestor, up to a face anchor, whose
/// own matrix is where the head it follows puts it.
pub(crate) fn world_transform(stage: &usd::Stage, path: &sdf::Path) -> Result<Mat4d, SceneRefusal> {
    world_transform_at(stage, path, None)
}

/// [`world_transform`] at `time`: each transform operation's value there, resolved from its
/// time samples, or its default value where `time` is `None`.
pub(crate) fn world_transform_at(
    stage: &usd::Stage,
    path: &sdf::Path,
    time: Option<usd::TimeCode>,
) -> Result<Mat4d, SceneRefusal> {
    let mut world = Mat4d::IDENTITY;
    // Nearest first, so each ancestor's transform goes on the right of what is below it, until
    // one drops the transforms above it.
    for at in ancestors_and_self(path) {
        let prim = stage.prim(at).map_err(SceneRefusal::stage)?;
        if is_face_anchor(&prim)? {
            return Ok(world * face_anchor_world(stage, &prim)?);
        }
        let (local, resets) = local_transform(&prim, time)?;
        world = world * local;
        if resets {
            break;
        }
    }
    Ok(world)
}

/// The first and last time a transform operation of the prim at `path` or of an ancestor its
/// transform composes through holds a time sample at, or `None` where none of them is sampled.
pub(crate) fn transform_time_span(
    stage: &usd::Stage,
    path: &sdf::Path,
) -> Result<Option<(f64, f64)>, SceneRefusal> {
    let mut span: Option<(f64, f64)> = None;
    for at in ancestors_and_self(path) {
        let prim = stage.prim(at).map_err(SceneRefusal::stage)?;
        // The head places a face anchor, not its own transform or its parents'.
        if is_face_anchor(&prim)? {
            break;
        }
        let order = order_of(&prim)?;
        for entry in order.iter().map(tf::Token::as_str) {
            if entry == RESET_XFORM_STACK {
                continue;
            }
            let name = entry.strip_prefix(INVERTED_OPERATION).unwrap_or(entry);
            let times = prim
                .attribute(name)
                .time_sample_times()
                .map_err(SceneRefusal::stage)?;
            if let (Some(&first), Some(&last)) = (times.first(), times.last()) {
                span = Some(match span {
                    Some((earliest, latest)) => (earliest.min(first), latest.max(last)),
                    None => (first, last),
                });
            }
        }
        if order
            .iter()
            .any(|entry| entry.as_str() == RESET_XFORM_STACK)
        {
            break;
        }
    }
    Ok(span)
}

#[cfg(test)]
mod tests;
