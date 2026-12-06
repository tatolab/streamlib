// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A prim's own transform as the position, rotation and scale a person edits: read straight
//! from its operations where they are USD's common `translate, rotateXYZ, scale`, and taken
//! apart from the matrix they compose to where they are anything else, such as the one
//! `transform` matrix a glTF node is read into.

use openusd::gf::Mat4d;
use openusd::{tf, usd};

use super::{RESET_XFORM_STACK, local_transform_in_order, order_of, triple_of};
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
/// and Z fall on one axis and the rotation is read as a quarter turn about Y and a turn about X
/// alone. It is well above the rounding of a matrix or quaternion stored as floats, whose
/// quarter turn about Y would otherwise read as half turns about X and Z.
const GIMBAL_LOCK_COSINE: f64 = 1e-5;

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

    /// The part of the pose the common operation `operation` sets, or `None` for any other.
    pub(crate) fn part_mut(&mut self, operation: &str) -> Option<&mut [f64; 3]> {
        match operation {
            TRANSLATE_OP => Some(&mut self.translate),
            ROTATE_XYZ_OP => Some(&mut self.rotate),
            SCALE_OP => Some(&mut self.scale),
            _ => None,
        }
    }
}

/// A prim's `xformOpOrder`, read once: what it lists, whether a `!resetXformStack!` comes
/// first, and which of USD's common operations it lists, in their order and none twice, where
/// those are all it lists.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpOrder {
    pub order: Vec<tf::Token>,
    pub resets: bool,
    /// `None` where the order lists anything else, such as a matrix, an orient, another
    /// rotation order, a pivot or an inverted operation.
    pub common: Option<Vec<&'static str>>,
}

impl OpOrder {
    pub(crate) fn of(prim: &usd::Prim) -> Result<Self, SceneRefusal> {
        let order = order_of(prim)?;
        let mut entries = order.iter().map(tf::Token::as_str).peekable();
        let resets = entries.next_if_eq(&RESET_XFORM_STACK).is_some();
        let mut common = Some(Vec::new());
        // Each must come after the one before it among the common operations.
        let mut next_allowed = 0;
        for entry in entries {
            let Some(at) = COMMON_OPS[next_allowed..]
                .iter()
                .position(|operation| *operation == entry)
            else {
                common = None;
                break;
            };
            next_allowed += at + 1;
            if let Some(listed) = common.as_mut() {
                listed.push(COMMON_OPS[next_allowed - 1]);
            }
        }
        Ok(Self {
            order,
            resets,
            common,
        })
    }
}

/// Whether `prim`, whose operations are `ops`, has a transform of its own: a transformable
/// type, or transform operations whatever its type.
pub(crate) fn is_transformable(prim: &usd::Prim, ops: &OpOrder) -> Result<bool, SceneRefusal> {
    let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
    Ok(!ops.order.is_empty()
        || type_name.is_some_and(|name| TRANSFORMABLE_TYPES.contains(&name.as_str())))
}

/// `prim`'s own transform as its pose, as it composes from every layer, its operations being
/// `ops`.
pub(crate) fn pose_of(prim: &usd::Prim, ops: &OpOrder) -> Result<PrimPose, SceneRefusal> {
    let Some(common) = &ops.common else {
        let (local, _) = local_transform_in_order(prim, &ops.order)?;
        return Ok(pose_of_the_matrix(local));
    };
    let mut pose = PrimPose::IDENTITY;
    for &operation in common {
        if let (Some(value), Some(part)) = (
            triple_of(&prim.attribute(operation)),
            pose.part_mut(operation),
        ) {
            *part = value;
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
    // the rotation's rows; an axis scaled to nothing leaves no row, which the others rebuild.
    let turned: [Option<[f64; 3]>; 3] = std::array::from_fn(|index| {
        (scale[index] != 0.0).then(|| rows[index].map(|component| component / scale[index]))
    });
    PrimPose {
        translate: [local[(3, 0)], local[(3, 1)], local[(3, 2)]],
        rotate: degrees_about_x_y_and_z(rotation_rows_from(turned)),
        scale,
    }
}

/// The rows of a rotation whose surviving rows are `turned`: a lost row is the cross product of
/// the two after it, as each row of a rotation is; where two are lost, the one before the
/// survivor is the axis least along it made square to it; where all are, no turn.
fn rotation_rows_from(turned: [Option<[f64; 3]>; 3]) -> [[f64; 3]; 3] {
    let cross = |[ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]| {
        [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut rows = turned;
    let lost = rows.iter().filter(|row| row.is_none()).count();
    if lost == 3 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    if lost == 2 {
        let survivor = rows.iter().position(Option::is_some).unwrap_or_default();
        let along = rows[survivor].unwrap_or_default();
        let least = (0..3)
            .min_by(|&a, &b| along[a].abs().total_cmp(&along[b].abs()))
            .unwrap_or_default();
        let mut axis = [0.0; 3];
        axis[least] = 1.0;
        let reach = dot(axis, along);
        let square: [f64; 3] = std::array::from_fn(|i| axis[i] - reach * along[i]);
        let length = dot(square, square).sqrt();
        rows[(survivor + 2) % 3] = Some(square.map(|component| component / length));
    }
    std::array::from_fn(|index| {
        rows[index].unwrap_or_else(|| {
            cross(
                rows[(index + 1) % 3].unwrap_or_default(),
                rows[(index + 2) % 3].unwrap_or_default(),
            )
        })
    })
}

/// The turns about X, then Y, then Z, in degrees, that the rotation `rows` makes. For a row
/// vector they compose as `Rx * Ry * Rz`, whose first row ends `-sin(y)`, whose last column
/// holds `sin(x) cos(y)` and `cos(x) cos(y)`, and whose first row starts `cos(y) cos(z)`,
/// `cos(y) sin(z)`.
fn degrees_about_x_y_and_z(rows: [[f64; 3]; 3]) -> [f64; 3] {
    let cos_y = rows[0][0].hypot(rows[0][1]);
    let (x, y, z) = if cos_y > GIMBAL_LOCK_COSINE {
        (
            rows[1][2].atan2(rows[2][2]),
            (-rows[0][2]).atan2(cos_y),
            rows[0][1].atan2(rows[0][0]),
        )
    } else {
        // With Y a quarter turn, X and Z turn about one axis: all of it is read as X, whose
        // rows are then `(_, cos(x), 0)` and `(_, -sin(x), 0)`.
        let quarter_turn = std::f64::consts::FRAC_PI_2.copysign(-rows[0][2]);
        ((-rows[2][1]).atan2(rows[1][1]), quarter_turn, 0.0)
    };
    // Adding zero turns a -0, which an exact zero turn can come out as, into the 0 a person
    // expects to read.
    [x, y, z].map(|radians| radians.to_degrees() + 0.0)
}
