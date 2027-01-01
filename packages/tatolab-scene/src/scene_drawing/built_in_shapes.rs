// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! USD's own shapes, `Sphere`, `Cube`, `Cylinder`, `Cone`, `Capsule` and `Plane`, which a file
//! gives by their sizes alone, as the faces they are drawn by.

use openusd::{gf, tf, usd};

use super::{number_of, value_of};

/// The prim types of USD's own shapes.
const BUILT_IN_SHAPES: [&str; 6] = ["Sphere", "Cube", "Cylinder", "Cone", "Capsule", "Plane"];

/// How many flat sides stand for a round one: a circle 600 pixels wide strays from its edge by
/// less than a pixel.
const SIDES_AROUND: u16 = 48;

/// How many rings of faces stand for half a sphere, each as high as a side is wide.
const RINGS_OF_HALF_A_SPHERE: u16 = SIDES_AROUND / 4;

/// Whether a prim of `type_name` is one of USD's own shapes.
pub(super) fn is_a_built_in_shape(type_name: &str) -> bool {
    BUILT_IN_SHAPES.contains(&type_name)
}

/// Whether a prim of `type_name` is drawn as a mesh: a `Mesh`, or one of USD's own shapes.
pub(crate) fn is_drawn_as_a_mesh(type_name: &str) -> bool {
    type_name == "Mesh" || is_a_built_in_shape(type_name)
}

/// The faces of a shape, counter-clockwise from outside, each corner with a point, a normal and
/// texture coordinates of its own.
#[derive(Debug, Default)]
pub(super) struct ShapeFaces {
    /// How many corners each face has.
    pub corner_counts: Vec<i32>,
    pub points: Vec<gf::Vec3f>,
    pub normals: Vec<gf::Vec3f>,
    pub texture_coordinates: Vec<gf::Vec2f>,
}

/// The faces of `prim`, one of USD's own shapes of type `type_name`, sized as it authors or as
/// USD's schema defaults it; none for a size below zero, or a prim of another type.
pub(super) fn faces_of_the_shape(prim: &usd::Prim, type_name: &str) -> ShapeFaces {
    let size = |name: &str, default: f64| number_of(&prim.attribute(name)).unwrap_or(default);
    let sizes = match type_name {
        "Sphere" => [size("radius", 1.0), 0.0],
        "Cube" => [size("size", 2.0); 2],
        "Cylinder" | "Cone" => [size("radius", 1.0), size("height", 2.0)],
        "Capsule" => [size("radius", 0.5), size("height", 1.0)],
        "Plane" => [size("width", 2.0), size("length", 2.0)],
        _ => return ShapeFaces::default(),
    };
    if !sizes.iter().all(|size| size.is_finite() && *size >= 0.0) {
        return ShapeFaces::default();
    }
    let axis = Axis::of(prim);
    let [radius, height] = sizes;
    let mut faces = ShapeFaces::default();
    match type_name {
        "Sphere" => faces.turn(Axis::Z, &rounded_profile(radius, 0.0)),
        "Cube" => {
            let half = radius / 2.0;
            for axis in [Axis::X, Axis::Y, Axis::Z] {
                faces.rectangle(axis, [half, half], half, Facing::Ahead);
                faces.rectangle(axis, [half, half], -half, Facing::Back);
            }
        }
        "Cylinder" => {
            faces.turn(axis, &straight_profile(radius, radius, height));
            faces.disk(axis, radius, height / 2.0, Facing::Ahead);
            faces.disk(axis, radius, -height / 2.0, Facing::Back);
        }
        "Cone" => {
            faces.turn(axis, &straight_profile(radius, 0.0, height));
            faces.disk(axis, radius, -height / 2.0, Facing::Back);
        }
        "Capsule" => faces.turn(axis, &rounded_profile(radius, height)),
        _ => {
            let [width, length] = sizes.map(|size| size / 2.0);
            // USD lays its width along X, or along Z where the plane faces X.
            let halves = match axis {
                Axis::Z => [width, length],
                Axis::X | Axis::Y => [length, width],
            };
            faces.rectangle(axis, halves, 0.0, Facing::Ahead);
        }
    }
    faces
}

/// The axis a shape stands along or faces.
#[derive(Debug, Clone, Copy)]
enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    /// The one `prim` authors, Z as USD's schema defaults it for one that authors none.
    fn of(prim: &usd::Prim) -> Self {
        let authored: Option<tf::Token> = value_of(prim, "axis");
        match authored.as_ref().map(tf::Token::as_str) {
            Some("X") => Self::X,
            Some("Y") => Self::Y,
            _ => Self::Z,
        }
    }

    /// The point, or direction, that lies `along` this axis and as far as `first` and `second` say
    /// along the two axes after it in turn, as Y and Z come after X.
    fn placed(self, [first, second]: [f64; 2], along: f64) -> gf::Vec3f {
        let [x, y, z] = match self {
            Self::X => [along, first, second],
            Self::Y => [second, along, first],
            Self::Z => [first, second, along],
        };
        [x as f32, y as f32, z as f32].into()
    }
}

/// Which way along its axis a flat face faces.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Facing {
    Ahead,
    Back,
}

impl Facing {
    /// The normal of a face on `axis` facing this way.
    fn normal(self, axis: Axis) -> gf::Vec3f {
        axis.placed([0.0; 2], if self == Self::Ahead { 1.0 } else { -1.0 })
    }
}

/// A ring of a shape turned about its axis.
#[derive(Debug, Clone, Copy)]
struct Ring {
    radius: f64,
    /// Where it lies along the axis.
    along: f64,
    /// Its normal's parts away from the axis and along it.
    normal: [f64; 2],
    /// How far up a picture laid around the shape it lies, 0 to 1.
    up: f64,
}

/// The side of a cylinder or cone `height` high, from `bottom` wide to `top`, its normals square
/// to its slope.
fn straight_profile(bottom: f64, top: f64, height: f64) -> Vec<Ring> {
    let slope = height.hypot(bottom - top);
    let normal = if slope > 0.0 {
        [height / slope, (bottom - top) / slope]
    } else {
        [1.0, 0.0]
    };
    [(bottom, -height / 2.0, 0.0), (top, height / 2.0, 1.0)]
        .map(|(radius, along, up)| Ring {
            radius,
            along,
            normal,
            up,
        })
        .to_vec()
}

/// Half a sphere of `radius` at each end of a side `height` high, which is a sphere at 0.
fn rounded_profile(radius: f64, height: f64) -> Vec<Ring> {
    let quarter = std::f64::consts::FRAC_PI_2;
    let length = height + 2.0 * quarter * radius;
    let half = |end: f64, first: u16, last: u16| {
        (first..=last).map(move |ring| {
            // How far round from the widest ring to the pole this one lies.
            let turned = f64::from(if end < 0.0 { last - ring } else { ring })
                / f64::from(RINGS_OF_HALF_A_SPHERE);
            let (sine, cosine) = (end * turned * quarter).sin_cos();
            // The pole is a point, which the cosine of a quarter turn rounds away from.
            let cosine = if turned < 1.0 { cosine } else { 0.0 };
            let from_the_middle = height / 2.0 + turned * quarter * radius;
            Ring {
                radius: radius * cosine,
                along: end * height / 2.0 + radius * sine,
                normal: [cosine, sine],
                up: if length > 0.0 {
                    0.5 + end * from_the_middle / length
                } else {
                    0.5
                },
            }
        })
    };
    let rings = half(-1.0, 0, RINGS_OF_HALF_A_SPHERE);
    // The widest ring of a sphere is both halves'.
    let first = u16::from(height <= 0.0);
    rings
        .chain(half(1.0, first, RINGS_OF_HALF_A_SPHERE))
        .collect()
}

/// The angle `side` of the sides around stands at; a half lies between two.
fn angle_at(side: f64) -> f64 {
    side / f64::from(SIDES_AROUND) * std::f64::consts::TAU
}

impl ShapeFaces {
    fn face(&mut self, corners: &[(gf::Vec3f, gf::Vec3f, [f64; 2])]) {
        self.corner_counts
            .push(i32::try_from(corners.len()).unwrap_or_default());
        for &(point, normal, [u, v]) in corners {
            self.points.push(point);
            self.normals.push(normal);
            self.texture_coordinates.push([u as f32, v as f32].into());
        }
    }

    /// The faces between each two of `rings`, from the lowest along `axis` to the highest.
    fn turn(&mut self, axis: Axis, rings: &[Ring]) {
        for pair in rings.windows(2) {
            let &[low, high] = pair else { continue };
            for side in 0..SIDES_AROUND {
                let (left, right) = (f64::from(side), f64::from(side) + 1.0);
                let corner = |ring: Ring, side: f64| {
                    let (sine, cosine) = angle_at(side).sin_cos();
                    let [away, along] = ring.normal;
                    (
                        axis.placed([ring.radius * cosine, ring.radius * sine], ring.along),
                        axis.placed([away * cosine, away * sine], along),
                        [side / f64::from(SIDES_AROUND), ring.up],
                    )
                };
                // A ring that is a point has one corner, halfway between the two sides of a face.
                let middle = f64::midpoint(left, right);
                if low.radius <= 0.0 {
                    self.face(&[corner(low, middle), corner(high, right), corner(high, left)]);
                } else if high.radius <= 0.0 {
                    self.face(&[corner(low, left), corner(low, right), corner(high, middle)]);
                } else {
                    self.face(&[
                        corner(low, left),
                        corner(low, right),
                        corner(high, right),
                        corner(high, left),
                    ]);
                }
            }
        }
    }

    /// A round face across `axis`, `along` it.
    fn disk(&mut self, axis: Axis, radius: f64, along: f64, facing: Facing) {
        let normal = facing.normal(axis);
        let corners: Vec<_> = (0..SIDES_AROUND)
            .map(|side| {
                let (sine, cosine) = angle_at(f64::from(side)).sin_cos();
                // Seen from behind, what goes around the axis goes the other way.
                let second = if facing == Facing::Ahead { sine } else { -sine };
                (
                    axis.placed([radius * cosine, radius * second], along),
                    normal,
                    [0.5 + cosine / 2.0, 0.5 + sine / 2.0],
                )
            })
            .collect();
        self.face(&corners);
    }

    /// A rectangle across `axis`, `along` it, reaching `halves` to each side of it.
    fn rectangle(&mut self, axis: Axis, halves: [f64; 2], along: f64, facing: Facing) {
        let normal = facing.normal(axis);
        let turned = if facing == Facing::Ahead { 1.0 } else { -1.0 };
        let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|[u, v]: [f64; 2]| {
            let across = [
                turned * (2.0 * u - 1.0) * halves[0],
                (2.0 * v - 1.0) * halves[1],
            ];
            (axis.placed(across, along), normal, [u, v])
        });
        self.face(&corners);
    }
}
