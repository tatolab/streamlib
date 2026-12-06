// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A prim's own transform as the position, rotation and scale a person edits: read straight
//! from its operations where they are USD's common `translate, rotateXYZ, scale`, and taken
//! apart from the matrix they compose to where they are anything else, such as the one
//! `transform` matrix a glTF node is read into.

use openusd::gf::Mat4d;
use openusd::{tf, usd};

pub(crate) use super::RESET_XFORM_STACK;
use super::{XFORM_OP_ORDER, local_transform, triple_of};
use crate::scene_refusal::SceneRefusal;

/// The translate operation of USD's common transform operations.
pub(crate) const TRANSLATE_OP: &str = "xformOp:translate";

/// The rotation operation of USD's common transform operations: degrees about X, then Y, then
/// Z.
pub(crate) const ROTATE_XYZ_OP: &str = "xformOp:rotateXYZ";

/// The scale operation of USD's common transform operations.
pub(crate) const SCALE_OP: &str = "xformOp:scale";

/// USD's common transform operations, in the order they are listed.
pub(crate) const COMMON_OPS: [&str; 3] = [TRANSLATE_OP, ROTATE_XYZ_OP, SCALE_OP];

/// The schema types a prim has a transform of its own in: every transformable type of
/// UsdGeom, UsdLux and UsdSkel.
const TRANSFORMABLE_TYPES: &[&str] = &[
    "Xform",
    "Mesh",
    "Cube",
    "Sphere",
    "Cylinder",
    "Cone",
    "Capsule",
    "Plane",
    "Points",
    "BasisCurves",
    "NurbsCurves",
    "NurbsPatch",
    "HermiteCurves",
    "TetMesh",
    "PointInstancer",
    "Camera",
    "SkelRoot",
    "Skeleton",
    "DistantLight",
    "SphereLight",
    "RectLight",
    "DiskLight",
    "CylinderLight",
    "DomeLight",
    "PortalLight",
    "GeometryLight",
];

/// Below this, the cosine of a rotation's turn about Y counts as zero, where the turns about X
/// and Z fall on one axis and the rotation is read as a turn about X alone.
const GIMBAL_LOCK_COSINE: f64 = 1e-9;

/// A prim's own transform as a person edits it: a point is scaled, then turned about X, Y and Z
/// in that order, then moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrimPose {
    pub translate: [f64; 3],
    /// Degrees about X, then Y, then Z.
    pub rotate: [f64; 3],
    pub scale: [f64; 3],
}

impl PrimPose {
    pub const IDENTITY: Self = Self {
        translate: [0.0; 3],
        rotate: [0.0; 3],
        scale: [1.0; 3],
    };
}

/// A prim's transform operations where they are USD's common ones: which of them it lists, in
/// their order and none twice, and whether a `!resetXformStack!` comes first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommonOps {
    pub resets: bool,
    pub listed: Vec<&'static str>,
}

/// Whether `prim` has a transform of its own: a transformable type, or transform operations
/// whatever its type.
pub(crate) fn is_transformable(prim: &usd::Prim) -> Result<bool, SceneRefusal> {
    let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
    if type_name.is_some_and(|name| TRANSFORMABLE_TYPES.contains(&name.as_str())) {
        return Ok(true);
    }
    Ok(!order_of(prim)?.is_empty())
}

/// `prim`'s `xformOpOrder`, empty where it lists none.
pub(crate) fn order_of(prim: &usd::Prim) -> Result<Vec<tf::Token>, SceneRefusal> {
    Ok(prim
        .attribute(XFORM_OP_ORDER)
        .get()
        .map_err(SceneRefusal::stage)?
        .unwrap_or_default())
}

/// `prim`'s operations where they are USD's common ones, or `None` where they are anything
/// else, such as a matrix, an orient, another rotation order, a pivot or an inverted operation.
pub(crate) fn common_ops(prim: &usd::Prim) -> Result<Option<CommonOps>, SceneRefusal> {
    let order = order_of(prim)?;
    let mut entries = order.iter().map(tf::Token::as_str).peekable();
    let resets = entries.next_if_eq(&RESET_XFORM_STACK).is_some();
    let mut listed = Vec::new();
    // Each must come after the one before it among the common operations.
    let mut next_allowed = 0;
    for entry in entries {
        let Some(at) = COMMON_OPS[next_allowed..]
            .iter()
            .position(|operation| *operation == entry)
        else {
            return Ok(None);
        };
        next_allowed += at + 1;
        listed.push(COMMON_OPS[next_allowed - 1]);
    }
    Ok(Some(CommonOps { resets, listed }))
}

/// `prim`'s own transform as its pose, as it composes from every layer.
pub(crate) fn pose_of(prim: &usd::Prim) -> Result<PrimPose, SceneRefusal> {
    let Some(common) = common_ops(prim)? else {
        let (local, _) = local_transform(prim)?;
        return Ok(pose_of_the_matrix(local));
    };
    let mut pose = PrimPose::IDENTITY;
    for operation in common.listed {
        let Some(value) = triple_of(&prim.attribute(operation)) else {
            continue;
        };
        match operation {
            TRANSLATE_OP => pose.translate = value,
            ROTATE_XYZ_OP => pose.rotate = value,
            _ => pose.scale = value,
        }
    }
    Ok(pose)
}

/// The pose a prim's own matrix composes to: its translation, its rows' lengths as the scale,
/// the X scale negative where the matrix mirrors, and what is left as turns about X, Y and Z.
/// Shear is not a pose's to hold, and is lost.
pub(crate) fn pose_of_the_matrix(local: Mat4d) -> PrimPose {
    let row = |index: usize| [local[(index, 0)], local[(index, 1)], local[(index, 2)]];
    let length = |[x, y, z]: [f64; 3]| (x * x + y * y + z * z).sqrt();
    let rows = [row(0), row(1), row(2)];
    let mut scale = rows.map(length);
    if local.determinant3() < 0.0 {
        scale[0] = -scale[0];
    }
    // Each row of the matrix is its axis scaled then turned, so dividing out the scale leaves
    // the rotation's rows.
    let turned: [[f64; 3]; 3] = std::array::from_fn(|index| {
        let divisor = if scale[index] == 0.0 {
            1.0
        } else {
            scale[index]
        };
        rows[index].map(|component| component / divisor)
    });
    PrimPose {
        translate: [local[(3, 0)], local[(3, 1)], local[(3, 2)]],
        rotate: degrees_about_x_y_and_z(turned),
        scale,
    }
}

/// The turns about X, then Y, then Z, in degrees, that the rotation `rows` makes. For a row
/// vector they compose as `Rx * Ry * Rz`, whose first row ends `-sin(y)`, whose last column
/// holds `sin(x) cos(y)` and `cos(x) cos(y)`, and whose first row starts `cos(y) cos(z)`,
/// `cos(y) sin(z)`.
fn degrees_about_x_y_and_z(rows: [[f64; 3]; 3]) -> [f64; 3] {
    let sin_y = (-rows[0][2]).clamp(-1.0, 1.0);
    let y = sin_y.asin();
    let (x, z) = if y.cos() > GIMBAL_LOCK_COSINE {
        (rows[1][2].atan2(rows[2][2]), rows[0][1].atan2(rows[0][0]))
    } else {
        // With Y a quarter turn, X and Z turn about one axis: all of it is read as X, whose
        // rows are then `(_, cos(x), 0)` and `(_, -sin(x), 0)`.
        ((-rows[2][1]).atan2(rows[1][1]), 0.0)
    };
    [x, y, z].map(|radians| radians.to_degrees() + 0.0)
}
