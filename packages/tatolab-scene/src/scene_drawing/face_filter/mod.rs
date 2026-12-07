// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The prims of a face filter: a `FaceAnchor` that moves what is under it with the head a Face
//! landmarks node sees, a `HeadOccluder` that hides what is behind that head and its face, and a
//! `CameraBackground` that draws the live video behind the scene.
//!
//! Face landmarks' head transform takes MediaPipe's canonical face, in centimetres, to where
//! the head is in front of the camera, the camera at the origin looking down its -Z with +Y up,
//! as a USD camera looks. A face anchor composes that under the stage's camera, so what is
//! under it sits on the face as the camera sees it.

mod face_surface;

use openusd::gf::{self, Mat4d};
use openusd::{sdf, tf, usd};

use super::drawn_meshes::is_invisible;
use super::lights_and_camera::drawn_camera;
use super::{DrawnMesh, ancestors_and_self, triple_of, world_transform};
use crate::scene_refusal::SceneRefusal;

/// The prim type that moves what is under it with a head.
pub(crate) const FACE_ANCHOR: &str = "FaceAnchor";

/// The face anchor's attribute a wire drives with Face landmarks' head transform.
pub const HEAD_TRANSFORM: &str = "headTransform";

/// The face anchor's attribute a wire drives with Face landmarks' face points, which the head
/// occluders under it hide what is behind the face with.
pub const FACE_POINTS: &str = "facePoints";

/// The face anchor's attribute naming the point of the face it is attached to.
const ATTACHMENT: &str = "attachment";

/// Where a head is before a face is seen: half a metre in front of the camera, looking at it.
const HEAD_TRANSFORM_UNSEEN: [f64; 3] = [0.0, 0.0, -50.0];

/// The stage's unit, in metres, where it authors no `metersPerUnit`, as USD defaults it.
const METRES_PER_UNIT_DEFAULT: f64 = 0.01;

/// The points of the canonical face a face anchor attaches to, in centimetres, by the token
/// its `attachment` names: MediaPipe's canonical face model's points, an eye the middle of its
/// two corners and the mouth the middle of its lips, and the head's centre between the ears.
/// The face looks along its +Z, its left toward +X.
const ATTACHMENTS: [(&str, [f64; 3]); 8] = [
    ("headCenter", HEAD_CENTER),
    ("noseBridge", [0.0, 3.271027, 5.236015]),
    ("noseTip", [0.0, -1.126865, 7.475604]),
    ("forehead", [0.0, 8.261778, 4.481535]),
    ("chin", [0.0, -9.403378, 4.264492]),
    ("mouth", [0.0, -4.268418, 5.312118]),
    ("leftEye", [3.1511455, 2.624618, 3.465663]),
    ("rightEye", [-3.1511455, 2.624618, 3.465663]),
];

/// The centre of the head, in the canonical face's centimetres: level with the ears and
/// halfway from the nose's tip to the back of the head.
const HEAD_CENTER: [f64; 3] = [0.0, 0.7, -2.5];

/// Where a head occluder's ellipsoid is centred, in the canonical face's centimetres: a
/// centimetre behind the head's centre, so its front stays behind the eyes.
const OCCLUDER_CENTRE: [f64; 3] = [0.0, 0.7, -3.5];

/// How far a head occluder reaches from its centre, in centimetres, where it authors no
/// `radii`: out to just inside the canonical face's temples, 7.7 cm to each side, so the far
/// arm of a pair of glasses resting on them hides behind the head while the near arm shows,
/// and behind the eyes and the nose's bridge, so every point a face anchor attaches to but the
/// head's centre stands in front of it.
const HEAD_RADII_DEFAULT: [f64; 3] = [7.6, 11.0, 7.0];

/// How many rings and segments a head occluder's ellipsoid is made of.
const OCCLUDER_RINGS: usize = 16;
const OCCLUDER_SEGMENTS: usize = 24;

/// A camera background: the live video an element of Scene Render's `cards` names, drawn behind
/// everything, as tall as the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnBackground {
    /// The background prim's path, which an element of Scene Render's `cards` names.
    pub path: String,
}

/// How many stage units a centimetre is.
fn units_per_centimetre(stage: &usd::Stage) -> f64 {
    let metres_per_unit = stage
        .stage_metadata("metersPerUnit")
        .ok()
        .flatten()
        .and_then(|value| f64::try_from(value).ok())
        .filter(|metres| metres.is_finite() && *metres > 0.0)
        .unwrap_or(METRES_PER_UNIT_DEFAULT);
    0.01 / metres_per_unit
}

/// The canonical face's point `attachment` names, the head's centre for one it does not name.
fn attachment_point(attachment: Option<&str>) -> [f64; 3] {
    ATTACHMENTS
        .iter()
        .find(|(token, _)| Some(*token) == attachment)
        .map_or(HEAD_CENTER, |(_, point)| *point)
}

fn attachment_of(prim: &usd::Prim) -> Option<tf::Token> {
    prim.attribute(ATTACHMENT).get::<tf::Token>().ok().flatten()
}

/// The path of the camera Scene Render looks through: the first visible camera of `stage`, in
/// prim order, or `None` for a stage without one.
pub(crate) fn first_camera_path(stage: &usd::Stage) -> Result<Option<sdf::Path>, SceneRefusal> {
    let mut paths = Vec::new();
    stage
        .traverse(usd::PrimPredicate::DEFAULT, |path| paths.push(path.clone()))
        .map_err(SceneRefusal::stage)?;
    for path in paths {
        let prim = stage.prim(path.clone()).map_err(SceneRefusal::stage)?;
        if is_of_type(&prim, "Camera")? && !is_invisible(stage, &path)? {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// The lens of the camera Scene Render looks through, or `None` for a stage without one or whose
/// camera is orthographic.
fn the_stage_cameras_lens(stage: &usd::Stage) -> Result<Option<face_surface::Lens>, SceneRefusal> {
    let Some(path) = first_camera_path(stage)? else {
        return Ok(None);
    };
    let camera = drawn_camera(stage, &stage.prim(path).map_err(SceneRefusal::stage)?)?;
    let half = |aperture: f32| f64::from(aperture) / (2.0 * f64::from(camera.focal_length));
    let lens = face_surface::Lens {
        half_width: half(camera.horizontal_aperture),
        half_height: half(camera.vertical_aperture),
    };
    Ok((!camera.orthographic
        && [lens.half_width, lens.half_height]
            .iter()
            .all(|half| half.is_finite() && *half > 0.0))
    .then_some(lens))
}

/// The world transform of the camera Scene Render looks through, or `None` for a stage without
/// one or whose camera is under a face anchor.
fn the_stage_cameras_world(stage: &usd::Stage) -> Result<Option<Mat4d>, SceneRefusal> {
    let Some(camera) = first_camera_path(stage)? else {
        return Ok(None);
    };
    if face_anchor_over(stage, &camera)?.is_some() {
        return Ok(None);
    }
    world_transform(stage, &camera).map(Some)
}

fn is_of_type(prim: &usd::Prim, type_name: &str) -> Result<bool, SceneRefusal> {
    Ok(prim
        .type_name()
        .map_err(SceneRefusal::stage)?
        .is_some_and(|token| token.as_str() == type_name))
}

/// Whether `prim` is a face anchor.
pub(crate) fn is_face_anchor(prim: &usd::Prim) -> Result<bool, SceneRefusal> {
    is_of_type(prim, FACE_ANCHOR)
}

/// The nearest face anchor at or above `path`, if one is.
pub(crate) fn face_anchor_over(
    stage: &usd::Stage,
    path: &sdf::Path,
) -> Result<Option<usd::Prim>, SceneRefusal> {
    for at in ancestors_and_self(path) {
        let prim = stage.prim(at).map_err(SceneRefusal::stage)?;
        if is_face_anchor(&prim)? {
            return Ok(Some(prim));
        }
    }
    Ok(None)
}

/// The head transform `anchor` is driven with, as USD writes a matrix, taking a row vector on
/// its left; a head half a metre in front of the camera before one is.
fn head_transform_of(anchor: &usd::Prim) -> Mat4d {
    anchor
        .attribute(HEAD_TRANSFORM)
        .get::<gf::Mat4d>()
        .ok()
        .flatten()
        .unwrap_or_else(|| Mat4d::translation(HEAD_TRANSFORM_UNSEEN))
}

/// The world transform of the face anchor `anchor`: its point of the head, where the stage's
/// camera sees the head, in the stage's units. Its own transform and its parents' are not
/// taken: the head moves it. A stage without a camera sees from the origin down -Z.
pub(crate) fn face_anchor_world(
    stage: &usd::Stage,
    anchor: &usd::Prim,
) -> Result<Mat4d, SceneRefusal> {
    let units = units_per_centimetre(stage);
    let attached_at = attachment_point(attachment_of(anchor).as_ref().map(tf::Token::as_str));
    let camera = the_stage_cameras_world(stage)?.unwrap_or(Mat4d::IDENTITY);
    // Row vectors: a point under the anchor, in stage units, is taken to centimetres, to the
    // attached point of the canonical face, through the head transform in front of the camera,
    // back to stage units, and through the camera into the stage.
    Ok(Mat4d::scale([1.0 / units; 3])
        * Mat4d::translation(attached_at)
        * head_transform_of(anchor)
        * Mat4d::scale([units; 3])
        * camera)
}

/// The face `anchor`'s wire drives into its face points, as triangles in the stage's units from
/// the point the anchor is attached to: the face as the stage's camera sees it, the camera shot
/// to match the video Face landmarks sees. None for an anchor no face points are wired into, or
/// a stage whose camera does not see them.
fn face_surface_of(
    stage: &usd::Stage,
    anchor: &usd::Prim,
    attached_at: [f64; 3],
    units: f64,
) -> Result<Option<Vec<[f32; 3]>>, SceneRefusal> {
    let Some(points) = anchor
        .attribute(FACE_POINTS)
        .get::<Vec<gf::Vec3f>>()
        .ok()
        .flatten()
    else {
        return Ok(None);
    };
    let Some(lens) = the_stage_cameras_lens(stage)? else {
        return Ok(None);
    };
    let points: Vec<[f64; 3]> = points
        .iter()
        .map(|point| [point.x, point.y, point.z].map(f64::from))
        .collect();
    Ok(
        face_surface::face_surface(&points, lens, head_transform_of(anchor), HEAD_CENTER).map(
            |triangles| {
                triangles
                    .iter()
                    .map(|corner| {
                        std::array::from_fn(|axis| {
                            ((corner[axis] - attached_at[axis]) * units) as f32
                        })
                    })
                    .collect()
            },
        ),
    )
}

/// The normal of each corner of `triangles`, three corners each: its triangle's.
fn flat_normals(triangles: &[[f32; 3]]) -> Vec<[f32; 3]> {
    triangles
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|corners| {
            let along = |to: usize| -> [f32; 3] {
                std::array::from_fn(|axis| corners[to][axis] - corners[0][axis])
            };
            let ([ax, ay, az], [bx, by, bz]) = (along(1), along(2));
            let normal = [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx];
            let length = normal
                .iter()
                .map(|component| component * component)
                .sum::<f32>()
                .sqrt();
            let unit = if length > 0.0 {
                normal.map(|component| component / length)
            } else {
                normal
            };
            [unit; 3]
        })
        .collect()
}

/// The head occluder `prim` as an ellipsoid, behind the head's centre when it is under a face
/// anchor, wherever on the face the anchor is attached; `radii` long along each axis, in the
/// stage's units. Its own transform moves it from there, rotating and scaling it about the
/// point the anchor is attached to. Under an anchor face points are wired into, it holds the
/// face's surface too, set back behind its skin, so the brow, the eye sockets and the nose hide
/// what is behind them.
pub fn drawn_head_occluder(
    stage: &usd::Stage,
    prim: &usd::Prim,
) -> Result<DrawnMesh, SceneRefusal> {
    let units = units_per_centimetre(stage);
    let radii = triple_of(&prim.attribute("radii"))
        .unwrap_or(HEAD_RADII_DEFAULT.map(|centimetres| centimetres * units));
    let (centre, face) = match face_anchor_over(stage, prim.path())? {
        Some(anchor) => {
            let attached_at =
                attachment_point(attachment_of(&anchor).as_ref().map(tf::Token::as_str));
            (
                std::array::from_fn(|axis| (OCCLUDER_CENTRE[axis] - attached_at[axis]) * units),
                face_surface_of(stage, &anchor, attached_at, units)?,
            )
        }
        None => ([0.0; 3], None),
    };
    let point = |ring: usize, segment: usize| {
        let polar = std::f64::consts::PI * ring as f64 / OCCLUDER_RINGS as f64;
        let around = std::f64::consts::TAU * segment as f64 / OCCLUDER_SEGMENTS as f64;
        let unit = [
            polar.sin() * around.sin(),
            polar.cos(),
            polar.sin() * around.cos(),
        ];
        let position: [f32; 3] =
            std::array::from_fn(|axis| (centre[axis] + unit[axis] * radii[axis]) as f32);
        (position, unit.map(|component| component as f32))
    };
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    for ring in 0..OCCLUDER_RINGS {
        for segment in 0..OCCLUDER_SEGMENTS {
            // Counter-clockwise seen from outside.
            for (ring_step, segment_step) in [(0, 0), (1, 0), (1, 1), (0, 0), (1, 1), (0, 1)] {
                let (position, normal) = point(ring + ring_step, segment + segment_step);
                positions.push(position);
                normals.push(normal);
            }
        }
    }
    if let Some(face) = face {
        normals.extend(flat_normals(&face));
        positions.extend(face);
    }
    Ok(DrawnMesh {
        path: prim.path().to_string(),
        world: world_transform(stage, prim.path())?,
        texture_coordinates: vec![[0.0; 2]; positions.len()],
        positions,
        normals,
        material: None,
        display_color: [1.0; 3],
        double_sided: true,
        corner_points: Vec::new(),
        blend_shapes: None,
        skin: None,
    })
}

#[cfg(test)]
mod tests;
