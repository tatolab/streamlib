// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a Scene Render node looks at a stage from: the stage's camera, or one that frames the
//! whole scene when it has none, or a view camera an editor steers, as the matrix the vertex
//! shader takes a corner to clip space with, and the depths it draws between.

use openusd::gf::{Mat4d, Range3d, Vec3d};

use super::DrawingTextures;
use crate::scene_drawing::{DrawnCamera, UpAxis};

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

/// The nearest depth drawn when nothing else bounds it, as a fraction of the scene's radius: at most
/// `NEAREST_DEPTH_CENTIMETERS`, as a sky dome makes that radius kilometers while the camera stands
/// in a room.
const NEAREST_DEPTH_FRACTION: f64 = 1e-3;
const NEAREST_DEPTH_CENTIMETERS: f64 = 1.0;

/// The smallest radius a scene is framed and drawn as, so a single point still has a view.
const SMALLEST_RADIUS: f64 = 1e-6;

/// A camera an editor steers, which an editor view of a stage is drawn through in place of the
/// stage's own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewCamera {
    /// Its world transform, which faces its -Z with its +Y up, as a USD camera does.
    pub world: Mat4d,
    pub vertical_field_of_view_degrees: f64,
}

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
    /// The matrix from the stage's space to the camera's, and the one from the camera's space
    /// to Vulkan's clip space, both taking a row vector on their left: `clip_columns` holds
    /// their product.
    pub view: Mat4d,
    pub projection: Mat4d,
}

/// The radius of the sphere around `bounds`: half its diagonal.
fn radius_of(bounds: &Range3d) -> f64 {
    (bounds.size().length() / 2.0).max(SMALLEST_RADIUS)
}

/// The world transform of a camera at `eye` looking at `target`, its +Y as near `up` as it can
/// be, facing its -Z as a USD camera does.
#[rustfmt::skip]
pub(super) fn looking_at(eye: Vec3d, target: Vec3d, up: Vec3d) -> Mat4d {
    let back = (eye - target).normalize();
    let mut right = up.cross(back);
    if right.length() < 1e-9 {
        right = Vec3d::from([1.0, 0.0, 0.0]);
    }
    let right = right.normalize();
    let camera_up = back.cross(right);
    Mat4d([
        right.x, right.y, right.z, 0.0, //
        camera_up.x, camera_up.y, camera_up.z, 0.0, //
        back.x, back.y, back.z, 0.0, //
        eye.x, eye.y, eye.z, 1.0,
    ])
}

/// The view `textures` is drawn through into a picture `width` by `height` pixels. A stage
/// without a camera is framed around `framed`, or around its own bounds when that is `None`,
/// so the framing can stay where an earlier drawing put it while the stage's prims move.
///
/// `camera_world` places the stage's camera there instead of where the drawing found it,
/// keeping its lens, as the camera stands at another time code of its time samples. A stage
/// without a camera ignores it.
pub fn drawing_view(
    textures: &DrawingTextures,
    width: u32,
    height: u32,
    framed: Option<Range3d>,
    camera_world: Option<Mat4d>,
    through: Option<&str>,
    copies: Option<Range3d>,
) -> DrawingView {
    looked_through(
        textures,
        width,
        height,
        LookingThrough::Stage {
            camera: textures.camera_looked_through(through),
            framed,
            camera_world,
        },
        copies,
    )
}

/// The view of `textures` an editor steers through `camera`, into a picture `width` by `height`
/// pixels, its vertical field of view `camera`'s whatever the picture's shape.
pub fn editor_drawing_view(
    textures: &DrawingTextures,
    width: u32,
    height: u32,
    camera: &ViewCamera,
    copies: Option<Range3d>,
) -> DrawingView {
    looked_through(
        textures,
        width,
        height,
        LookingThrough::Editor(camera),
        copies,
    )
}

/// Which camera a view looks through.
enum LookingThrough<'a> {
    /// `camera` of the stage, at `camera_world` where that is set, or the one framing `framed`
    /// where the stage has none.
    Stage {
        camera: Option<&'a DrawnCamera>,
        framed: Option<Range3d>,
        camera_world: Option<Mat4d>,
    },
    /// A view camera an editor steers.
    Editor(&'a ViewCamera),
}

/// The tangent of half a field of view of `degrees`.
fn tan_half_angle(degrees: f64) -> f64 {
    (degrees / 2.0).to_radians().tan()
}

/// Half the frame of the stage's `camera` across and up: at a distance of one for a perspective
/// lens, at any for an orthographic one.
fn half_the_frame_of(camera: &DrawnCamera) -> [f64; 2] {
    if camera.orthographic {
        [camera.horizontal_aperture, camera.vertical_aperture]
            .map(|aperture| f64::from(aperture) / DrawnCamera::APERTURE_UNITS_PER_SCENE_UNIT / 2.0)
    } else {
        camera.tan_half_angles()
    }
}

/// Half of what a picture `aspect` times as wide as it is high shows of a camera whose frame
/// reaches `half_width` and `half_height`: matched on the side whose proportion is tighter, so
/// the frame lies whole inside the picture and one of another shape is never stretched.
fn half_seen_in_a_picture([half_width, half_height]: [f64; 2], aspect: f64) -> [f64; 2] {
    let half_height = half_height.max(f64::EPSILON);
    let half_width = half_width.max(f64::EPSILON);
    if aspect >= half_width / half_height {
        [half_height * aspect, half_height]
    } else {
        [half_width, half_width / aspect]
    }
}

impl DrawingTextures {
    /// The camera a view of the stage looks through: the one at `through`, or the stage's first
    /// for `None` and for a path no visible camera has. `None` for a stage without one.
    pub fn camera_looked_through(&self, through: Option<&str>) -> Option<&DrawnCamera> {
        through
            .and_then(|path| self.cameras.iter().find(|camera| camera.path == path))
            .or_else(|| self.cameras.first())
    }

    /// Each camera with half of what a picture `width` by `height` pixels shows through it,
    /// across and up, as `half_the_frame_of` measures it.
    pub fn cameras_seen_through(&self, width: u32, height: u32) -> Vec<(&DrawnCamera, [f64; 2])> {
        let aspect = f64::from(width.max(1)) / f64::from(height.max(1));
        self.cameras
            .iter()
            .map(|camera| {
                let half_seen = half_seen_in_a_picture(half_the_frame_of(camera), aspect);
                (camera, half_seen)
            })
            .collect()
    }
}

fn looked_through(
    textures: &DrawingTextures,
    width: u32,
    height: u32,
    looking: LookingThrough<'_>,
    copies: Option<Range3d>,
) -> DrawingView {
    let aspect = f64::from(width.max(1)) / f64::from(height.max(1));
    let bounds = textures
        .bounds
        .unwrap_or(Range3d::new([-1.0; 3].into(), [1.0; 3].into()));
    let radius = radius_of(&bounds);
    // The camera's world transform, the tangents of half its horizontal and vertical fields of
    // view (or half its width and height, for an orthographic one) and the depths it may draw
    // between.
    let (world, half_width, half_height, orthographic, clipping) = match looking {
        LookingThrough::Editor(camera) => {
            let tan_half_angle = tan_half_angle(camera.vertical_field_of_view_degrees);
            (
                camera.world,
                tan_half_angle * aspect,
                tan_half_angle,
                false,
                (0.0, f64::INFINITY),
            )
        }
        LookingThrough::Stage {
            camera: Some(camera),
            camera_world,
            ..
        } => {
            let orthographic = camera.orthographic;
            let [half_width, half_height] = half_the_frame_of(camera);
            let [near, far] = camera.clipping_range.map(f64::from);
            (
                camera_world.unwrap_or(camera.world),
                half_width,
                half_height,
                orthographic,
                (near, far),
            )
        }
        LookingThrough::Stage {
            camera: None,
            framed,
            ..
        } => {
            let framed = framed.unwrap_or(bounds);
            let framed_radius = radius_of(&framed);
            let (direction, up) = match textures.up_axis {
                UpAxis::Y => (FRAMING_CAMERA_DIRECTION_Y_UP, [0.0, 1.0, 0.0]),
                UpAxis::Z => (FRAMING_CAMERA_DIRECTION_Z_UP, [0.0, 0.0, 1.0]),
            };
            let tan_half_angle = tan_half_angle(FRAMING_CAMERA_FIELD_OF_VIEW_DEGREES);
            // Far enough that the sphere about the scene fits the narrower of the two fields.
            let narrower = tan_half_angle.min(tan_half_angle * aspect).atan();
            let distance = FRAMING_MARGIN * framed_radius / narrower.sin();
            let center = framed.midpoint();
            let eye = center + Vec3d::from(direction).normalize() * distance;
            (
                looking_at(eye, center, up.into()),
                tan_half_angle * aspect,
                tan_half_angle,
                false,
                (
                    framed_radius.min(radius) * NEAREST_DEPTH_FRACTION,
                    f64::INFINITY,
                ),
            )
        }
    };
    let view = world.inverse_above(0.0).unwrap_or(Mat4d::IDENTITY);
    let eye = world.transform([0.0; 3].into());
    let forward = world.transform_dir([0.0, 0.0, -1.0].into()).normalize();

    // How far ahead of the camera each corner of the scene's box is, and of its copies' box, which
    // the scene's bounds leave out.
    let ahead = [Some(bounds), copies]
        .into_iter()
        .flatten()
        .flat_map(|drawn| drawn.corners())
        .map(|corner| -view.transform(corner).z);
    let (nearest, farthest) = ahead.fold(
        (f64::INFINITY, f64::NEG_INFINITY),
        |(nearest, farthest), depth| (nearest.min(depth), farthest.max(depth)),
    );
    let (clip_near, clip_far) = clipping;
    // The camera's own near plane where it has a usable one, so geometry behind the eye never
    // pushes it out past what the camera sees.
    let usable_near = if clip_near > 0.0 {
        clip_near
    } else {
        (radius * NEAREST_DEPTH_FRACTION)
            .min(textures.units_per_centimeter * NEAREST_DEPTH_CENTIMETERS)
    };
    // Tightened to the scene's box where the box lies ahead, inside the camera's own range.
    let mut near = if nearest > 0.0 {
        usable_near.max(nearest * (1.0 - DEPTH_RANGE_SLACK))
    } else {
        usable_near
    };
    let mut far = clip_far.min(farthest.max(0.0) * (1.0 + DEPTH_RANGE_SLACK));
    if far <= near * (1.0 + 1e-6) {
        if clip_far.is_finite() && clip_far > usable_near {
            // The scene lies outside the camera's range: the range clips it as it should.
            (near, far) = (usable_near, clip_far);
        } else {
            far = near + 2.0 * radius;
        }
    }

    let [scale_x, scale_y] =
        half_seen_in_a_picture([half_width, half_height], aspect).map(|half| 1.0 / half);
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
        eye: [eye.x as f32, eye.y as f32, eye.z as f32],
        forward: [forward.x as f32, forward.y as f32, forward.z as f32],
        near: near as f32,
        far: far as f32,
        orthographic,
        view,
        projection,
    }
}

#[cfg(test)]
mod tests;
