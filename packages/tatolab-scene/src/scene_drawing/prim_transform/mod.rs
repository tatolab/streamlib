// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The transform a prim composes to: its own transform operations, in its `xformOpOrder`, over
//! its parents'. USD multiplies a row vector on the left, so a point `p` lands at `p * M`, a
//! prim's local matrix is its operations' matrices from the last listed to the first, and its
//! world matrix is its local matrix times its parent's.

use openusd::gf::Mat4d;
use openusd::{gf, sdf, tf, usd};

use super::face_filter::{FACE_ANCHOR, face_anchor_world};
use super::{ancestors_and_self, number_of, triple_of};
use crate::scene_refusal::SceneRefusal;

mod pivot_and_axes;
pub(crate) mod prim_pose;

pub use pivot_and_axes::PivotAndAxes;

/// The attribute that lists a prim's transform operations, in the order they apply.
pub(crate) const XFORM_OP_ORDER: &str = "xformOpOrder";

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

/// The matrix of the transform operation `name` on `prim`, or `None` for an operation the prim
/// has no value for, which USD treats as the identity.
fn operation_matrix(prim: &usd::Prim, name: &str) -> Result<Option<Mat4d>, SceneRefusal> {
    let attribute = prim.attribute(name);
    // `xformOp:<kind>` or `xformOp:<kind>:<suffix>`.
    let kind = name
        .strip_prefix("xformOp:")
        .and_then(|rest| rest.split(':').next())
        .unwrap_or_default();
    Ok(match kind {
        "translate" => triple_of(&attribute).map(Mat4d::translation),
        "scale" => triple_of(&attribute).map(Mat4d::scale),
        "rotateX" | "rotateY" | "rotateZ" => {
            let axis = kind.chars().last().unwrap_or('Z');
            number_of(&attribute).map(|degrees| rotation_about(axis, degrees))
        }
        "rotateXYZ" | "rotateXZY" | "rotateYXZ" | "rotateYZX" | "rotateZXY" | "rotateZYX" => {
            triple_of(&attribute).map(|[x, y, z]| {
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
        "orient" => match attribute.get::<gf::Quatd>() {
            Ok(Some(double)) => Some(Mat4d::from_quat(double)),
            _ => attribute
                .get::<gf::Quatf>()
                .map_err(SceneRefusal::stage)?
                .map(Mat4d::from_quat),
        },
        "transform" => attribute.get().map_err(SceneRefusal::stage)?,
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

/// `prim`'s own transform, and whether its `xformOpOrder` drops its parents' transforms.
fn local_transform(prim: &usd::Prim) -> Result<(Mat4d, bool), SceneRefusal> {
    local_transform_in_order(prim, &order_of(prim)?)
}

/// `prim`'s own transform from the operations `order` lists, and whether it drops its
/// parents' transforms.
fn local_transform_in_order(
    prim: &usd::Prim,
    order: &[tf::Token],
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
        let Some(matrix) = operation_matrix(prim, name)? else {
            continue;
        };
        let matrix = if invert {
            matrix.inverse().unwrap_or(Mat4d::IDENTITY)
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
    let mut world = Mat4d::IDENTITY;
    // Nearest first, so each ancestor's transform goes on the right of what is below it, until
    // one drops the transforms above it.
    for at in ancestors_and_self(path) {
        let prim = stage.prim(at).map_err(SceneRefusal::stage)?;
        if prim
            .type_name()
            .map_err(SceneRefusal::stage)?
            .is_some_and(|type_name| type_name.as_str() == FACE_ANCHOR)
        {
            return Ok(world * face_anchor_world(stage, &prim)?);
        }
        let (local, resets) = local_transform(&prim)?;
        world = world * local;
        if resets {
            break;
        }
    }
    Ok(world)
}

#[cfg(test)]
mod tests;
