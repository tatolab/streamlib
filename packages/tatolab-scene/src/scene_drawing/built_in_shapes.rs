// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! USD's own shapes, `Sphere`, `Cube`, `Cylinder`, `Cone`, `Capsule` and `Plane`, which a file
//! gives by their sizes alone, as the faces they are drawn by.

use openusd::{gf, tf, usd};

use super::{number_of, value_of};
use crate::scene_refusal::SceneRefusal;

/// How many flat sides stand for a round one: a circle 600 pixels wide strays from its edge by
/// less than a pixel.
const SIDES_AROUND: u16 = 48;

/// How many rings of faces stand for half a sphere, each as high as a side is wide.
const RINGS_OF_HALF_A_SPHERE: u16 = SIDES_AROUND / 4;

/// Whether a prim of `type_name` is drawn as a mesh: a `Mesh`, or one of USD's own shapes.
pub(crate) fn is_drawn_as_a_mesh(type_name: &str) -> bool {
    type_name == "Mesh" || ShapeType::named(type_name).is_some()
}

/// The prim types of USD's own shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShapeType {
    Sphere,
    Cube,
    Cylinder,
    Cone,
    Capsule,
    Plane,
}

impl ShapeType {
    fn named(type_name: &str) -> Option<Self> {
        Some(match type_name {
            "Sphere" => Self::Sphere,
            "Cube" => Self::Cube,
            "Cylinder" => Self::Cylinder,
            "Cone" => Self::Cone,
            "Capsule" => Self::Capsule,
            "Plane" => Self::Plane,
            _ => return None,
        })
    }
}

/// A prim that is one of USD's own shapes.
#[derive(Debug)]
pub(super) struct BuiltInShape<'a> {
    prim: &'a usd::Prim,
    shape_type: ShapeType,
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

impl<'a> BuiltInShape<'a> {
    /// `prim` as the shape it is, or `None` for a prim of any other type.
    pub(super) fn of(prim: &'a usd::Prim) -> Result<Option<Self>, SceneRefusal> {
        let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
        Ok(type_name
            .and_then(|type_name| ShapeType::named(type_name.as_str()))
            .map(|shape_type| Self { prim, shape_type }))
    }

    /// Whether USD's schema has it drawn from both sides where it does not say.
    pub(super) fn is_double_sided_by_default(&self) -> bool {
        self.shape_type == ShapeType::Plane
    }

    /// The size the attribute `name` authors, or `default`, USD's schema's, where it authors none;
    /// `None` for one below zero.
    fn size(&self, name: &str, default: f64) -> Option<f64> {
        let size = number_of(&self.prim.attribute(name)).unwrap_or(default);
        (size.is_finite() && size >= 0.0).then_some(size)
    }

    /// Its faces; none for a size below zero.
    pub(super) fn faces(&self) -> ShapeFaces {
        self.faces_of_its_sizes().unwrap_or_default()
    }

    fn faces_of_its_sizes(&self) -> Option<ShapeFaces> {
        let axis = Axis::of(self.prim);
        let mut faces = ShapeFaces::default();
        match self.shape_type {
            ShapeType::Sphere => {
                faces.turn(Axis::Z, &rounded_profile(self.size("radius", 1.0)?, 0.0));
            }
            ShapeType::Cube => {
                let half = self.size("size", 2.0)? / 2.0;
                for axis in [Axis::X, Axis::Y, Axis::Z] {
                    faces.rectangle(axis, [half, half], half, Facing::Ahead);
                    faces.rectangle(axis, [half, half], half, Facing::Back);
                }
            }
            ShapeType::Cylinder => {
                let (radius, height) = (self.size("radius", 1.0)?, self.size("height", 2.0)?);
                faces.turn(axis, &straight_profile(radius, radius, height));
                faces.disk(axis, radius, height / 2.0, Facing::Ahead);
                faces.disk(axis, radius, height / 2.0, Facing::Back);
            }
            ShapeType::Cone => {
                let (radius, height) = (self.size("radius", 1.0)?, self.size("height", 2.0)?);
                faces.turn(axis, &straight_profile(radius, 0.0, height));
                faces.disk(axis, radius, height / 2.0, Facing::Back);
            }
            ShapeType::Capsule => {
                let (radius, height) = (self.size("radius", 0.5)?, self.size("height", 1.0)?);
                faces.turn(axis, &rounded_profile(radius, height));
            }
            ShapeType::Plane => {
                let halves = [
                    self.size("width", 2.0)? / 2.0,
                    self.size("length", 2.0)? / 2.0,
                ];
                faces.rectangle(axis, halves, 0.0, Facing::Ahead);
            }
        }
        Some(faces)
    }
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
    /// 1 for what lies ahead along the axis, -1 for what lies back.
    fn sign(self) -> f64 {
        match self {
            Self::Ahead => 1.0,
            Self::Back => -1.0,
        }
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

    /// A round face across `axis`, `away` from the middle on the side it faces.
    fn disk(&mut self, axis: Axis, radius: f64, away: f64, facing: Facing) {
        let sign = facing.sign();
        let normal = axis.placed([0.0; 2], sign);
        let corners: Vec<_> = (0..SIDES_AROUND)
            .map(|side| {
                let (sine, cosine) = angle_at(f64::from(side)).sin_cos();
                (
                    // Seen from behind, what goes around the axis goes the other way.
                    axis.placed([radius * cosine, sign * radius * sine], sign * away),
                    normal,
                    [0.5 + cosine / 2.0, 0.5 + sine / 2.0],
                )
            })
            .collect();
        self.face(&corners);
    }

    /// A rectangle across `axis`, `away` from the middle on the side it faces, reaching
    /// `halves` to each side of it: its width, along X or, where it faces along X, Z, and its
    /// length. A picture's width lies along its width, upright where Y is up.
    fn rectangle(&mut self, axis: Axis, halves: [f64; 2], away: f64, facing: Facing) {
        let sign = facing.sign();
        let normal = axis.placed([0.0; 2], sign);
        let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|[u, v]: [f64; 2]| {
            let (right, up) = ((2.0 * u - 1.0) * halves[0], (2.0 * v - 1.0) * halves[1]);
            let across = match axis {
                Axis::X => [up, -sign * right],
                Axis::Y => [-sign * up, right],
                Axis::Z => [sign * right, up],
            };
            (axis.placed(across, sign * away), normal, [u, v])
        });
        self.face(&corners);
    }
}
