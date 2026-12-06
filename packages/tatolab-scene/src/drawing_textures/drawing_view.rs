// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a Scene Render node looks at a stage from: the stage's camera, or one that frames the
//! whole scene when it has none, as the matrix the vertex shader takes a corner to clip space
//! with, and the depths it draws between.

use openusd::gf::Mat4d;

use super::{Bounds, DrawingTextures};
use crate::scene_drawing::UpAxis;

/// The vertical field of view of the camera that frames a scene without one, in degrees.
const FRAMING_CAMERA_FIELD_OF_VIEW_DEGREES: f64 = 45.0;

/// The direction the framing camera looks at a Y-up scene from, before it is made unit length:
/// from the front, a little to the right and above, as a viewer opens a model.
const FRAMING_CAMERA_DIRECTION_Y_UP: [f64; 3] = [0.35, 0.3, 1.0];

/// The same direction for a Z-up scene, whose front faces -Y.
const FRAMING_CAMERA_DIRECTION_Z_UP: [f64; 3] = [0.35, -1.0, 0.3];

/// How much room the framing camera leaves around the sphere about the scene.
const FRAMING_MARGIN: f64 = 1.1;

/// How far past the scene's nearest and farthest points the depths drawn reach, as a fraction
/// of each, so nothing on them is clipped.
const DEPTH_RANGE_SLACK: f64 = 0.02;

/// What the shaders look through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawingView {
    /// The matrix from the stage's space to Vulkan's clip space, as its four columns, so a
    /// point `p` lands at `(dot(p, c0), dot(p, c1), dot(p, c2), dot(p, c3))`.
    pub clip_columns: [[f32; 4]; 4],
    /// Where the camera is.
    pub eye: [f32; 3],
    /// Which way it looks, unit length.
    pub forward: [f32; 3],
    /// The nearest and farthest distances along `forward` it draws.
    pub near: f32,
    pub far: f32,
    pub orthographic: bool,
}

fn subtracted(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn crossed(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let length = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2])
        .sqrt()
        .max(f64::EPSILON);
    a.map(|component| component / length)
}

/// The world transform of a camera at `eye` looking at `target`, its +Y as near `up` as it can
/// be, facing its -Z as a USD camera does.
fn looking_at(eye: [f64; 3], target: [f64; 3], up: [f64; 3]) -> Mat4d {
    let back = unit(subtracted(eye, target));
    let mut right = crossed(up, back);
    if right.iter().all(|component| component.abs() < 1e-9) {
        right = [1.0, 0.0, 0.0];
    }
    let right = unit(right);
    let camera_up = crossed(back, right);
    Mat4d([
        right[0],
        right[1],
        right[2],
        0.0, //
        camera_up[0],
        camera_up[1],
        camera_up[2],
        0.0, //
        back[0],
        back[1],
        back[2],
        0.0, //
        eye[0],
        eye[1],
        eye[2],
        1.0,
    ])
}

/// The view `textures` is drawn through into a picture `width` by `height` pixels. A stage
/// without a camera is framed around `framed`, or around its own bounds when that is `None`,
/// so the framing can stay where an earlier drawing put it while the stage's prims move.
pub fn drawing_view(
    textures: &DrawingTextures,
    width: u32,
    height: u32,
    framed: Option<Bounds>,
) -> DrawingView {
    let aspect = f64::from(width.max(1)) / f64::from(height.max(1));
    let bounds = textures.bounds.unwrap_or(Bounds {
        lowest: [-1.0; 3],
        highest: [1.0; 3],
    });
    let radius = bounds.radius().max(1e-6);
    let framed = framed.unwrap_or(bounds);
    let framed_radius = framed.radius().max(1e-6);
    // The camera's world transform, the tangent of half its vertical field of view (or half
    // its height, for an orthographic one) and the depths it may draw between.
    let (world, half_height, orthographic, clipping) = match &textures.camera {
        Some(camera) => {
            let orthographic = camera.orthographic;
            let half_height = if orthographic {
                f64::from(camera.vertical_aperture) / 20.0
            } else {
                f64::from(camera.vertical_aperture) / (2.0 * f64::from(camera.focal_length))
            };
            let [near, far] = camera.clipping_range.map(f64::from);
            (camera.world, half_height, orthographic, (near, far))
        }
        None => {
            let (direction, up) = match textures.up_axis {
                UpAxis::Y => (FRAMING_CAMERA_DIRECTION_Y_UP, [0.0, 1.0, 0.0]),
                UpAxis::Z => (FRAMING_CAMERA_DIRECTION_Z_UP, [0.0, 0.0, 1.0]),
            };
            let half_angle = (FRAMING_CAMERA_FIELD_OF_VIEW_DEGREES / 2.0).to_radians();
            // Far enough that the sphere about the scene fits the narrower of the two fields.
            let narrower = half_angle.tan().min(half_angle.tan() * aspect).atan();
            let distance = FRAMING_MARGIN * framed_radius / narrower.sin();
            let centre = framed.centre();
            let eye: [f64; 3] =
                std::array::from_fn(|axis| centre[axis] + unit(direction)[axis] * distance);
            (
                looking_at(eye, centre, up),
                half_angle.tan(),
                false,
                (framed_radius.min(radius) * 1e-3, f64::INFINITY),
            )
        }
    };
    let view = world.inverse().unwrap_or(Mat4d::IDENTITY);
    let eye = [world[(3, 0)], world[(3, 1)], world[(3, 2)]];
    let forward = unit([-world[(2, 0)], -world[(2, 1)], -world[(2, 2)]]);

    // How far ahead of the camera each corner of the scene's box is.
    let ahead: Vec<f64> = bounds
        .corners()
        .iter()
        .map(|corner| -view.transform((*corner).into()).z)
        .collect();
    let nearest = ahead.iter().copied().fold(f64::INFINITY, f64::min);
    let farthest = ahead.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let (clip_near, clip_far) = clipping;
    let mut near = if nearest > 0.0 {
        clip_near.max(nearest * (1.0 - DEPTH_RANGE_SLACK))
    } else {
        clip_near.max(radius * 1e-3)
    };
    let mut far = clip_far.min(farthest.max(0.0) * (1.0 + DEPTH_RANGE_SLACK));
    if orthographic {
        near = if nearest > 0.0 { near } else { clip_near };
    }
    if !far.is_finite() || far <= near * (1.0 + 1e-6) {
        far = near + 2.0 * radius;
    }
    near = near.max(f64::EPSILON);

    let scale_y = 1.0 / half_height.max(f64::EPSILON);
    let scale_x = scale_y / aspect;
    // Row-vector projections into Vulkan's clip space: y points down and depth runs 0 at near
    // to 1 at far, the camera looking down its -Z.
    let projection = if orthographic {
        Mat4d([
            scale_x,
            0.0,
            0.0,
            0.0, //
            0.0,
            -scale_y,
            0.0,
            0.0, //
            0.0,
            0.0,
            -1.0 / (far - near),
            0.0, //
            0.0,
            0.0,
            -near / (far - near),
            1.0,
        ])
    } else {
        Mat4d([
            scale_x,
            0.0,
            0.0,
            0.0, //
            0.0,
            -scale_y,
            0.0,
            0.0, //
            0.0,
            0.0,
            far / (near - far),
            -1.0, //
            0.0,
            0.0,
            near * far / (near - far),
            0.0,
        ])
    };
    let clip = view * projection;
    DrawingView {
        clip_columns: std::array::from_fn(|column| {
            std::array::from_fn(|row| clip[(row, column)] as f32)
        }),
        eye: eye.map(|value| value as f32),
        forward: forward.map(|value| value as f32),
        near: near as f32,
        far: far as f32,
        orthographic,
    }
}
