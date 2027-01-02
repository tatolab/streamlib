// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The transform a prim composes to: its own transform operations, in its `xformOpOrder`, over
//! its parents'. USD multiplies a row vector on the left, so a point `p` lands at `p * M`, a
//! prim's local matrix is its operations' matrices from the last listed to the first, and its
//! world matrix is its local matrix times its parent's.

use openusd::gf::Mat4d;
use openusd::{gf, sdf, tf, usd, vt};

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

/// Whether `attribute` does nothing but place its prim: a transform operation, or their order.
pub(crate) fn places_a_prim(attribute: &str) -> bool {
    attribute == XFORM_OP_ORDER || is_a_transform_operation(attribute)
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

/// Where a transform operation's value is read from.
trait ReadsAnOperation {
    fn triple(&self) -> Option<[f64; 3]>;
    fn number(&self) -> Option<f64>;
    /// The rotation of a quaternion.
    fn rotation(&self) -> Result<Option<Mat4d>, SceneRefusal>;
    fn matrix(&self) -> Result<Option<Mat4d>, SceneRefusal>;
}

/// An attribute's value at a time, its default value where that is `None`.
impl ReadsAnOperation for (usd::Attribute, Option<usd::TimeCode>) {
    fn triple(&self) -> Option<[f64; 3]> {
        triple_at(&self.0, self.1)
    }

    fn number(&self) -> Option<f64> {
        number_at(&self.0, self.1)
    }

    fn rotation(&self) -> Result<Option<Mat4d>, SceneRefusal> {
        Ok(match self.0.get_at::<gf::Quatd>(self.1) {
            Ok(Some(double)) => Some(Mat4d::from_quat(double)),
            _ => self
                .0
                .get_at::<gf::Quatf>(self.1)
                .map_err(SceneRefusal::stage)?
                .map(Mat4d::from_quat),
        })
    }

    fn matrix(&self) -> Result<Option<Mat4d>, SceneRefusal> {
        self.0.get_at(self.1).map_err(SceneRefusal::stage)
    }
}

/// A value no attribute holds yet, of a double or float type.
impl ReadsAnOperation for vt::Value {
    fn triple(&self) -> Option<[f64; 3]> {
        match self {
            Self::Vec3d(double) => Some([double.x, double.y, double.z]),
            Self::Vec3f(float) => Some([float.x, float.y, float.z].map(f64::from)),
            _ => None,
        }
    }

    fn number(&self) -> Option<f64> {
        match self {
            Self::Double(double) => Some(*double),
            Self::Float(float) => Some(f64::from(*float)),
            _ => None,
        }
    }

    fn rotation(&self) -> Result<Option<Mat4d>, SceneRefusal> {
        Ok(match self {
            Self::Quatd(double) => Some(Mat4d::from_quat(*double)),
            Self::Quatf(float) => Some(Mat4d::from_quat(*float)),
            _ => None,
        })
    }

    fn matrix(&self) -> Result<Option<Mat4d>, SceneRefusal> {
        Ok(match self {
            Self::Matrix4d(matrix) => Some(*matrix),
            _ => None,
        })
    }
}

/// The matrix of the transform operation `name` whose value `read` reads, or `None` for one with no
/// value, which USD treats as the identity.
fn matrix_of_the_operation(
    name: &str,
    read: &impl ReadsAnOperation,
) -> Result<Option<Mat4d>, SceneRefusal> {
    // `xformOp:<kind>` or `xformOp:<kind>:<suffix>`.
    let kind = name
        .strip_prefix("xformOp:")
        .and_then(|rest| rest.split(':').next())
        .unwrap_or_default();
    Ok(match kind {
        "translate" => read.triple().map(Mat4d::translation),
        "scale" => read.triple().map(Mat4d::scale),
        "rotateX" | "rotateY" | "rotateZ" => {
            let axis = kind.chars().last().unwrap_or('Z');
            read.number().map(|degrees| rotation_about(axis, degrees))
        }
        "rotateXYZ" | "rotateXZY" | "rotateYXZ" | "rotateYZX" | "rotateZXY" | "rotateZYX" => {
            read.triple().map(|[x, y, z]| {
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
        "orient" => read.rotation()?,
        "transform" => read.matrix()?,
        _ => None,
    })
}

/// The matrix the transform operation `name` has with the value `value`, or `None` where the value is
/// of another type than its attribute is read as.
pub(crate) fn matrix_with_the_value(
    name: &str,
    value: &vt::Value,
) -> Result<Option<Mat4d>, SceneRefusal> {
    matrix_of_the_operation(name, value)
}

/// One entry of an `xformOpOrder`.
pub(crate) enum OrderEntry<'a> {
    /// It drops every parent's transform and what is listed before it.
    Resets,
    /// The operation of this name, applied inverted where `inverted` says.
    Operation { name: &'a str, inverted: bool },
}

impl<'a> OrderEntry<'a> {
    pub(crate) fn of(entry: &'a tf::Token) -> Self {
        let entry = entry.as_str();
        if entry == RESET_XFORM_STACK {
            return Self::Resets;
        }
        match entry.strip_prefix(INVERTED_OPERATION) {
            Some(name) => Self::Operation {
                name,
                inverted: true,
            },
            None => Self::Operation {
                name: entry,
                inverted: false,
            },
        }
    }
}

/// `matrix`, an operation's, as it applies: inverted where `inverted` says.
pub(crate) fn as_it_applies(matrix: Mat4d, inverted: bool) -> Mat4d {
    if inverted {
        matrix.inverse_above(0.0).unwrap_or(Mat4d::IDENTITY)
    } else {
        matrix
    }
}

/// The matrix of the transform operation `name` on `prim` at `time`, its default value where
/// `time` is `None`, or `None` for an operation the prim has no value for, which USD treats as
/// the identity.
pub(crate) fn operation_matrix(
    prim: &usd::Prim,
    name: &str,
    time: Option<usd::TimeCode>,
) -> Result<Option<Mat4d>, SceneRefusal> {
    matrix_of_the_operation(name, &(prim.attribute(name), time))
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
    local_transform_by(order, |name| operation_matrix(prim, name, time))
}

/// The transform the operations `order` lists compose to, each having the matrix `matrix_of` names
/// it, and whether it drops its parents' transforms.
pub(crate) fn local_transform_by(
    order: &[tf::Token],
    matrix_of: impl Fn(&str) -> Result<Option<Mat4d>, SceneRefusal>,
) -> Result<(Mat4d, bool), SceneRefusal> {
    let mut resets = false;
    let mut local = Mat4d::IDENTITY;
    // The last listed applies to a point first, so each operation goes on the left of those
    // listed before it.
    for entry in order.iter().map(OrderEntry::of) {
        match entry {
            OrderEntry::Resets => {
                resets = true;
                local = Mat4d::IDENTITY;
            }
            OrderEntry::Operation { name, inverted } => {
                if let Some(matrix) = matrix_of(name)? {
                    local = as_it_applies(matrix, inverted) * local;
                }
            }
        }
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
    world_transform_by(stage, path, |prim| local_transform(prim, time))
}

/// [`world_transform`] with each prim's own transform, and whether that drops its parents', as
/// `local_of` has it.
pub(crate) fn world_transform_by(
    stage: &usd::Stage,
    path: &sdf::Path,
    local_of: impl Fn(&usd::Prim) -> Result<(Mat4d, bool), SceneRefusal>,
) -> Result<Mat4d, SceneRefusal> {
    let mut world = Mat4d::IDENTITY;
    // Nearest first, so each ancestor's transform goes on the right of what is below it, until
    // one drops the transforms above it.
    for at in ancestors_and_self(path) {
        let prim = stage.prim(at).map_err(SceneRefusal::stage)?;
        if is_face_anchor(&prim)? {
            return Ok(world * face_anchor_world(stage, &prim)?);
        }
        let (local, resets) = local_of(&prim)?;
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
        for times in sampled_times_of_each_operation(&prim, &order)? {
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

/// Each time a transform operation of the prim at `path` itself holds a time sample at, in order;
/// empty where none of them is sampled.
pub(crate) fn own_transform_sample_times(
    stage: &usd::Stage,
    path: &sdf::Path,
) -> Result<Vec<f64>, SceneRefusal> {
    let prim = stage.prim(path.clone()).map_err(SceneRefusal::stage)?;
    let mut times = sampled_times_of_each_operation(&prim, &order_of(&prim)?)?.concat();
    times.sort_by(f64::total_cmp);
    times.dedup();
    Ok(times)
}

/// The times each transform operation of `prim` that `order` lists holds a time sample at.
fn sampled_times_of_each_operation(
    prim: &usd::Prim,
    order: &[tf::Token],
) -> Result<Vec<Vec<f64>>, SceneRefusal> {
    order
        .iter()
        .map(tf::Token::as_str)
        .filter(|entry| *entry != RESET_XFORM_STACK)
        .map(|entry| {
            let name = entry.strip_prefix(INVERTED_OPERATION).unwrap_or(entry);
            prim.attribute(name)
                .time_sample_times()
                .map_err(SceneRefusal::stage)
        })
        .collect()
}

#[cfg(test)]
mod tests;
