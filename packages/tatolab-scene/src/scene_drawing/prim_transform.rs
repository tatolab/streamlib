// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The transform a prim composes to: its own transform operations, in its `xformOpOrder`, over
//! its parents'. USD multiplies a row vector on the left, so a point `p` lands at `p * M`, a
//! prim's local matrix is its operations' matrices from the last listed to the first, and its
//! world matrix is its local matrix times its parent's.

use openusd::{gf, sdf, tf, usd};

use crate::scene_refusal::SceneRefusal;

/// A 4×4 matrix in USD's convention, row by row, a point's row vector multiplied on its left,
/// with the translation in the last row.
pub type RowMatrix = [f64; 16];

/// The matrix that leaves every point where it is.
pub const IDENTITY: RowMatrix = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

/// The attribute that lists a prim's transform operations, in the order they apply.
const XFORM_OP_ORDER: &str = "xformOpOrder";

/// The entry of an `xformOpOrder` that drops every parent's transform.
const RESET_XFORM_STACK: &str = "!resetXformStack!";

/// The prefix of an entry of an `xformOpOrder` that applies the operation inverted.
const INVERTED_OPERATION: &str = "!invert!";

/// `a` then `b`: a point goes through `a` first.
pub fn multiplied(a: &RowMatrix, b: &RowMatrix) -> RowMatrix {
    let mut product = [0.0; 16];
    for row in 0..4 {
        for column in 0..4 {
            product[row * 4 + column] = (0..4).map(|k| a[row * 4 + k] * b[k * 4 + column]).sum();
        }
    }
    product
}

/// Where `point` lands under `matrix`.
pub fn transformed_point(matrix: &RowMatrix, [x, y, z]: [f64; 3]) -> [f64; 3] {
    let column = |c: usize| x * matrix[c] + y * matrix[4 + c] + z * matrix[8 + c] + matrix[12 + c];
    let w = column(3);
    let w = if w.abs() > f64::EPSILON { w } else { 1.0 };
    [column(0) / w, column(1) / w, column(2) / w]
}

/// Where `direction` points under `matrix`, without its translation.
pub fn transformed_direction(matrix: &RowMatrix, [x, y, z]: [f64; 3]) -> [f64; 3] {
    let column = |c: usize| x * matrix[c] + y * matrix[4 + c] + z * matrix[8 + c];
    [column(0), column(1), column(2)]
}

/// `matrix` inverted, or `None` for one that flattens space.
pub fn inverted(matrix: &RowMatrix) -> Option<RowMatrix> {
    let mut work = *matrix;
    let mut inverse = IDENTITY;
    for column in 0..4 {
        let pivot = (column..4).max_by(|&a, &b| {
            work[a * 4 + column]
                .abs()
                .total_cmp(&work[b * 4 + column].abs())
        })?;
        if work[pivot * 4 + column].abs() < 1e-12 {
            return None;
        }
        for k in 0..4 {
            work.swap(column * 4 + k, pivot * 4 + k);
            inverse.swap(column * 4 + k, pivot * 4 + k);
        }
        let scale = work[column * 4 + column];
        for k in 0..4 {
            work[column * 4 + k] /= scale;
            inverse[column * 4 + k] /= scale;
        }
        for row in (0..4).filter(|&row| row != column) {
            let factor = work[row * 4 + column];
            for k in 0..4 {
                work[row * 4 + k] -= factor * work[column * 4 + k];
                inverse[row * 4 + k] -= factor * inverse[column * 4 + k];
            }
        }
    }
    Some(inverse)
}

fn translation([x, y, z]: [f64; 3]) -> RowMatrix {
    let mut matrix = IDENTITY;
    matrix[12] = x;
    matrix[13] = y;
    matrix[14] = z;
    matrix
}

fn scaling([x, y, z]: [f64; 3]) -> RowMatrix {
    let mut matrix = IDENTITY;
    matrix[0] = x;
    matrix[5] = y;
    matrix[10] = z;
    matrix
}

/// A rotation of `degrees` about the axis numbered `axis` (0 for X, 1 for Y, 2 for Z).
fn rotation_about(axis: usize, degrees: f64) -> RowMatrix {
    let (sine, cosine) = degrees.to_radians().sin_cos();
    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut matrix = IDENTITY;
    matrix[a * 4 + a] = cosine;
    matrix[a * 4 + b] = sine;
    matrix[b * 4 + a] = -sine;
    matrix[b * 4 + b] = cosine;
    matrix
}

/// The rotation a unit quaternion `w + xi + yj + zk` makes.
fn rotation_of_quaternion(w: f64, x: f64, y: f64, z: f64) -> RowMatrix {
    let length = (w * w + x * x + y * y + z * z).sqrt();
    if length < f64::EPSILON {
        return IDENTITY;
    }
    let (w, x, y, z) = (w / length, x / length, y / length, z / length);
    [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + w * z),
        2.0 * (x * z - w * y),
        0.0,
        2.0 * (x * y - w * z),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + w * x),
        0.0,
        2.0 * (x * z + w * y),
        2.0 * (y * z - w * x),
        1.0 - 2.0 * (x * x + y * y),
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

/// The composed value of `attribute` as three numbers, double or float.
fn triple_of(attribute: &usd::Attribute) -> Result<Option<[f64; 3]>, SceneRefusal> {
    if let Ok(Some(double)) = attribute.get::<gf::Vec3d>() {
        return Ok(Some([double.x, double.y, double.z]));
    }
    let float: Option<gf::Vec3f> = attribute.get().map_err(SceneRefusal::stage)?;
    Ok(float.map(|float| [float.x, float.y, float.z].map(f64::from)))
}

/// The composed value of `attribute` as one number, double or float.
fn number_of(attribute: &usd::Attribute) -> Result<Option<f64>, SceneRefusal> {
    if let Ok(Some(double)) = attribute.get::<f64>() {
        return Ok(Some(double));
    }
    let float: Option<f32> = attribute.get().map_err(SceneRefusal::stage)?;
    Ok(float.map(f64::from))
}

/// The matrix of the transform operation `name` on `prim`, or `None` for an operation the prim
/// has no value for, which USD treats as the identity.
fn operation_matrix(prim: &usd::Prim, name: &str) -> Result<Option<RowMatrix>, SceneRefusal> {
    let attribute = prim.attribute(name);
    // `xformOp:<kind>` or `xformOp:<kind>:<suffix>`.
    let kind = name
        .strip_prefix("xformOp:")
        .and_then(|rest| rest.split(':').next())
        .unwrap_or_default();
    Ok(match kind {
        "translate" => triple_of(&attribute)?.map(translation),
        "scale" => triple_of(&attribute)?.map(scaling),
        "rotateX" => number_of(&attribute)?.map(|degrees| rotation_about(0, degrees)),
        "rotateY" => number_of(&attribute)?.map(|degrees| rotation_about(1, degrees)),
        "rotateZ" => number_of(&attribute)?.map(|degrees| rotation_about(2, degrees)),
        "rotateXYZ" | "rotateXZY" | "rotateYXZ" | "rotateYZX" | "rotateZXY" | "rotateZYX" => {
            triple_of(&attribute)?.map(|degrees| {
                // The letters name the order the rotations apply in, the first applying first.
                kind["rotate".len()..]
                    .chars()
                    .map(|letter| match letter {
                        'X' => 0,
                        'Y' => 1,
                        _ => 2,
                    })
                    .fold(IDENTITY, |matrix, axis| {
                        multiplied(&matrix, &rotation_about(axis, degrees[axis]))
                    })
            })
        }
        "orient" => {
            if let Ok(Some(double)) = attribute.get::<gf::Quatd>() {
                Some(rotation_of_quaternion(
                    double.w, double.x, double.y, double.z,
                ))
            } else {
                let float: Option<gf::Quatf> = attribute.get().map_err(SceneRefusal::stage)?;
                float.map(|float| {
                    rotation_of_quaternion(
                        float.w.into(),
                        float.x.into(),
                        float.y.into(),
                        float.z.into(),
                    )
                })
            }
        }
        "transform" => {
            let matrix: Option<gf::Mat4d> = attribute.get().map_err(SceneRefusal::stage)?;
            matrix.map(|matrix| matrix.0)
        }
        _ => None,
    })
}

/// `prim`'s own transform, and whether its `xformOpOrder` drops its parents' transforms.
pub fn local_transform(prim: &usd::Prim) -> Result<(RowMatrix, bool), SceneRefusal> {
    let order: Vec<tf::Token> = prim
        .attribute(XFORM_OP_ORDER)
        .get()
        .map_err(SceneRefusal::stage)?
        .unwrap_or_default();
    let mut resets = false;
    let mut local = IDENTITY;
    // The last listed applies to a point first, so each operation goes on the left of those
    // listed before it.
    for entry in order.iter().map(tf::Token::as_str) {
        if entry == RESET_XFORM_STACK {
            resets = true;
            local = IDENTITY;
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
            inverted(&matrix).unwrap_or(IDENTITY)
        } else {
            matrix
        };
        local = multiplied(&matrix, &local);
    }
    Ok((local, resets))
}

/// The matrix the prim at `path` composes to through every ancestor.
pub fn world_transform(stage: &usd::Stage, path: &sdf::Path) -> Result<RowMatrix, SceneRefusal> {
    let mut chain = Vec::new();
    let mut current = Some(path.clone());
    while let Some(at) = current {
        if at.is_abs_root() {
            break;
        }
        current = at.parent();
        chain.push(at);
    }
    let mut world = IDENTITY;
    for at in chain.iter().rev() {
        let prim = stage.prim(at.clone()).map_err(SceneRefusal::stage)?;
        let (local, resets) = local_transform(&prim)?;
        world = if resets {
            local
        } else {
            multiplied(&local, &world)
        };
    }
    Ok(world)
}

#[cfg(test)]
mod tests;
