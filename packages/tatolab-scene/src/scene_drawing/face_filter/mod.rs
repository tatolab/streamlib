// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The prims of a face filter: a `FaceAnchor` that moves what is under it with the head a Face
//! landmarks node sees, a `HeadOccluder` that hides what is behind that head, and a
//! `CameraBackground` that draws the live video behind the scene.
//!
//! Face landmarks' head transform takes MediaPipe's canonical face, in centimeters, to where
//! the head is in front of the camera, the camera at the origin looking down its -Z with +Y up,
//! as a USD camera looks. A face anchor composes that under the stage's camera, so what is
//! under it sits on the face as the camera sees it.

use openusd::gf::{self, Mat4d};
use openusd::{sdf, tf, usd};

use super::drawn_meshes::is_invisible;
use super::{DrawnMesh, ancestors_and_self, triple_of, world_transform};
use crate::scene_refusal::SceneRefusal;

/// The prim type that moves what is under it with a head.
pub(crate) const FACE_ANCHOR: &str = "FaceAnchor";

/// The face anchor's attribute a wire drives with Face landmarks' head transform.
pub const HEAD_TRANSFORM: &str = "headTransform";

/// The face anchor's attribute naming the point of the face it is attached to.
const ATTACHMENT: &str = "attachment";

/// Where a head is before a face is seen: half a meter in front of the camera, looking at it.
const HEAD_TRANSFORM_UNSEEN: [f64; 3] = [0.0, 0.0, -50.0];

/// The stage's unit, in meters, where it authors no `metersPerUnit`, as USD defaults it.
const METERS_PER_UNIT_DEFAULT: f64 = 0.01;

/// The points of the canonical face a face anchor attaches to, in centimeters, by the token
/// its `attachment` names: MediaPipe's canonical face model's points, an eye the middle of its
/// two corners and the mouth the middle of its lips, and the head's center between the ears.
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

/// The center of the head, in the canonical face's centimeters: level with the ears and
/// halfway from the nose's tip to the back of the head.
const HEAD_CENTER: [f64; 3] = [0.0, 0.7, -2.5];

/// The middle of the canonical face's 468 points, in its centimeters, which the depths of the
/// face points Face landmarks hands on are measured from: each frame's points' depths average 0.
const FACE_POINTS_MIDDLE: [f64; 3] = [0.0, -0.676, 4.159];

/// How far forward of the canonical face's origin, which the head transform carries, the plane a
/// live face hides nothing in front of is, in centimeters: half a centimeter ahead of the eyes,
/// so what is worn on the face, such as the frame of a pair of glasses, always shows, while what
/// runs back past it, such as their arms, hides behind the face.
const FRONT_PLANE_FORWARD: f64 = 4.0;

/// Where a head occluder is centered, in the canonical face's centimeters: a centimeter behind
/// the head's center, so its front stays behind the eyes.
const OCCLUDER_CENTER: [f64; 3] = [0.0, 0.7, -3.5];

/// How far a head occluder reaches from its center, in centimeters, where it authors no
/// `radii`: out to inside the canonical face's temples, 7.7 cm to each side, so the near arm of
/// a pair of glasses resting on them shows, and behind the eyes and the nose's bridge, so every
/// point a face anchor attaches to but the head's center stands in front of it.
const HEAD_RADII_DEFAULT: [f64; 3] = [7.2, 11.0, 7.0];

/// How square a head occluder is seen from above: the exponent of the superellipse its level
/// cuts are, 2 for an ellipse. A head is flat at its sides and back, so at 4 the occluder fills
/// out beside the head from the temples back, where the far arm of a pair of glasses runs and an
/// ellipse as wide at the temples curves away from it. The arm's first few centimeters behind
/// its hinge, ahead of the temple, stay outside: seen from a turned head's far side they pass in
/// front of the face, as on a real head, and the near arm's same stretch must not fall inside.
const OCCLUDER_SQUARENESS: f64 = 4.0;

/// How many rings and segments a head occluder is made of.
const OCCLUDER_RINGS: usize = 16;
const OCCLUDER_SEGMENTS: usize = 24;

/// A camera background: the live video an element of Scene Render's `cards` names, drawn behind
/// everything, as tall as the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnBackground {
    /// The background prim's path, which an element of Scene Render's `cards` names.
    pub path: String,
}

/// The live face a head occluder under a face anchor also hides what is behind with: Scene
/// Render's vertex stage builds its surface from the face points wired into Scene Render's
/// `face_points`, each point where the stage's camera sees it on the video, and draws nothing of
/// it while none are wired.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnFace {
    /// The head occluder prim's path.
    pub path: String,
    /// Takes a point in front of the stage's camera, in centimeters, the camera at the origin
    /// looking down its -Z with +Y up, into the stage.
    pub world: Mat4d,
    /// How far in front of the camera the middle of the face's points is, in centimeters, which
    /// the face points' depths are measured from.
    pub points_depth: f64,
    /// The plane the face hides nothing in front of, in front of the camera in centimeters: which
    /// way the face looks, then how far along that the plane is from the camera, so a point `p`
    /// is in front of it where `facing · p` is more.
    pub front_plane: [f64; 4],
}

/// How many meters one of the stage's units is.
pub(crate) fn meters_per_unit(stage: &usd::Stage) -> f64 {
    stage
        .stage_metadata("metersPerUnit")
        .ok()
        .flatten()
        .and_then(|value| f64::try_from(value).ok())
        .filter(|meters| meters.is_finite() && *meters > 0.0)
        .unwrap_or(METERS_PER_UNIT_DEFAULT)
}

/// How many stage units a centimeter is.
pub(crate) fn units_per_centimeter(stage: &usd::Stage) -> f64 {
    0.01 / meters_per_unit(stage)
}

/// The canonical face's point `attachment` names, the head's center for one it does not name.
fn attachment_point(attachment: Option<&str>) -> [f64; 3] {
    ATTACHMENTS
        .iter()
        .find(|(token, _)| Some(*token) == attachment)
        .map_or(HEAD_CENTER, |(_, point)| *point)
}

fn attachment_of(prim: &usd::Prim) -> Option<tf::Token> {
    prim.attribute(ATTACHMENT).get::<tf::Token>().ok().flatten()
}

/// The path of the camera a face is seen through: the first visible camera of `stage`, in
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

/// The world transform of the camera a face is seen through, or `None` for a stage without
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
/// its left; a head half a meter in front of the camera before one is.
fn head_transform_of(anchor: &usd::Prim) -> Mat4d {
    anchor
        .attribute(HEAD_TRANSFORM)
        .get::<gf::Mat4d>()
        .ok()
        .flatten()
        .unwrap_or_else(|| Mat4d::translation(HEAD_TRANSFORM_UNSEEN))
}

/// The transform taking a point in front of the stage's camera, in centimeters, the camera at
/// the origin looking down its -Z with +Y up, into the stage. A stage without a camera sees from
/// the origin down -Z.
fn camera_centimeters_into_the_stage(stage: &usd::Stage) -> Result<Mat4d, SceneRefusal> {
    let camera = the_stage_cameras_world(stage)?.unwrap_or(Mat4d::IDENTITY);
    Ok(Mat4d::scale([units_per_centimeter(stage); 3]) * camera)
}

/// The world transform of the face anchor `anchor`: its point of the head, where the stage's
/// camera sees the head, in the stage's units. Its own transform and its parents' are not
/// taken: the head moves it. A stage without a camera sees from the origin down -Z.
pub(crate) fn face_anchor_world(
    stage: &usd::Stage,
    anchor: &usd::Prim,
) -> Result<Mat4d, SceneRefusal> {
    let units = units_per_centimeter(stage);
    let attached_at = attachment_point(attachment_of(anchor).as_ref().map(tf::Token::as_str));
    // Row vectors: a point under the anchor, in stage units, is taken to centimeters, to the
    // attached point of the canonical face, through the head transform in front of the camera,
    // and from there into the stage.
    Ok(Mat4d::scale([1.0 / units; 3])
        * Mat4d::translation(attached_at)
        * head_transform_of(anchor)
        * camera_centimeters_into_the_stage(stage)?)
}

/// The live face the head occluder `prim` under the face anchor `anchor` also hides what is
/// behind with, where the anchor's head transform puts the head.
pub fn drawn_face(
    stage: &usd::Stage,
    prim: &usd::Prim,
    anchor: &usd::Prim,
) -> Result<DrawnFace, SceneRefusal> {
    let head = head_transform_of(anchor);
    let points_middle = head.transform(FACE_POINTS_MIDDLE.into());
    let facing = head.transform_dir([0.0, 0.0, 1.0].into()).normalize();
    let on_the_plane = head.transform([0.0, 0.0, FRONT_PLANE_FORWARD].into());
    Ok(DrawnFace {
        path: prim.path().to_string(),
        world: camera_centimeters_into_the_stage(stage)?,
        points_depth: -points_middle.z,
        front_plane: [facing.x, facing.y, facing.z, facing.dot(on_the_plane)],
    })
}

/// The head occluder `prim`, behind the head's center when it is under the face anchor `anchor`,
/// wherever on the face the anchor is attached; `radii` long along each axis, in the stage's
/// units. Its own transform moves it from there, rotating and scaling it about the point the
/// anchor is attached to.
pub fn drawn_head_occluder(
    stage: &usd::Stage,
    prim: &usd::Prim,
    anchor: Option<&usd::Prim>,
) -> Result<DrawnMesh, SceneRefusal> {
    let units = units_per_centimeter(stage);
    let radii = triple_of(&prim.attribute("radii"))
        .unwrap_or(HEAD_RADII_DEFAULT.map(|centimeters| centimeters * units));
    let center = match anchor {
        Some(anchor) => {
            let attached_at =
                attachment_point(attachment_of(anchor).as_ref().map(tf::Token::as_str));
            std::array::from_fn(|axis| (OCCLUDER_CENTER[axis] - attached_at[axis]) * units)
        }
        None => [0.0; 3],
    };
    let (positions, normals) = head_occluder_corners(center, radii);
    Ok(DrawnMesh {
        path: prim.path().to_string(),
        world: world_transform(stage, prim.path())?,
        // It maps no texture.
        tangents: normals
            .iter()
            .map(|&normal| super::tangent_perpendicular_to(normal))
            .collect(),
        texture_coordinates: vec![[0.0; 2]; positions.len()].into(),
        second_texture_coordinates: None,
        positions: positions.into(),
        normals: normals.into(),
        material: None,
        display_color: [1.0; 3],
        double_sided: true,
        part: 0,
        corner_points: Vec::new().into(),
        blend_shapes: None,
        skin: None,
    })
}

/// The corners of a head occluder centered at `center` and `radii` long along each axis, three
/// to a triangle, and the normal at each: a body whose level cuts are superellipses of
/// `OCCLUDER_SQUARENESS` and whose upright cuts through its center are ellipses.
fn head_occluder_corners(center: [f64; 3], radii: [f64; 3]) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
    // `value` raised to `power` with its sign kept.
    let signed_power = |value: f64, power: f64| value.signum() * value.abs().powf(power);
    let point = |ring: usize, segment: usize| {
        let polar = std::f64::consts::PI * ring as f64 / OCCLUDER_RINGS as f64;
        let around = std::f64::consts::TAU * segment as f64 / OCCLUDER_SEGMENTS as f64;
        let (side, front) = (around.sin(), around.cos());
        let level_cut = [side, front].map(|axis| signed_power(axis, 2.0 / OCCLUDER_SQUARENESS));
        let on_the_ring =
            |[side, front]: [f64; 2]| [polar.sin() * side, polar.cos(), polar.sin() * front];
        let unit = on_the_ring(level_cut);
        let position: [f32; 3] =
            std::array::from_fn(|axis| (center[axis] + unit[axis] * radii[axis]) as f32);
        // The body's surface gradient there, a radius stretching the gradient by its inverse.
        let leaning =
            on_the_ring(level_cut.map(|axis| signed_power(axis, OCCLUDER_SQUARENESS - 1.0)));
        let normal =
            gf::Vec3d::from(std::array::from_fn(|axis| leaning[axis] / radii[axis])).normalize();
        (
            position,
            <[f64; 3]>::from(normal).map(|component| component as f32),
        )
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
    (positions, normals)
}

#[cfg(test)]
mod tests;
