// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which mesh of a drawing is drawn at a point of a picture, as an editor picks a prim by
//! clicking its view, and where that mesh's pivot and axes lie, as an editor draws a gizmo on it.

use openusd::gf::{Mat4d, Vec3d};

use super::DrawingView;

/// A mesh as picking reads it: its prim's path and its triangles.
#[derive(Debug, Clone, PartialEq)]
pub struct PickableMesh {
    pub path: String,
    /// The transform that takes its corners into the stage's space.
    pub world: Mat4d,
    /// Each corner's position in the mesh's own space, three to a triangle.
    pub positions: Vec<[f32; 3]>,
}

/// Where a mesh's own origin lies in the stage's space, and the directions its own X, Y and Z
/// point along there, each unit length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PivotAndAxes {
    pub pivot: Vec3d,
    pub axes: [Vec3d; 3],
}

impl PickableMesh {
    pub fn pivot_and_axes(&self) -> PivotAndAxes {
        let axis = |direction: [f64; 3]| self.world.transform_dir(direction.into()).normalize();
        PivotAndAxes {
            pivot: self.world.transform([0.0; 3].into()),
            axes: [
                axis([1.0, 0.0, 0.0]),
                axis([0.0, 1.0, 0.0]),
                axis([0.0, 0.0, 1.0]),
            ],
        }
    }
}

/// The mesh of `meshes` drawn nearest the camera at `point` of a picture `width` by `height`
/// pixels drawn through `view`, `point` in pixels from the picture's top left, the top-left
/// pixel's centre at `(0.5, 0.5)`; `None` where no mesh is drawn there. Both faces of every
/// triangle are picked, between the near and far depths the view draws.
pub fn mesh_drawn_at<'a>(
    meshes: &'a [PickableMesh],
    view: &DrawingView,
    point: [f64; 2],
    width: u32,
    height: u32,
) -> Option<&'a PickableMesh> {
    let clip_to_stage = (view.view * view.projection).inverse()?;
    // Vulkan's clip space: x from -1 at the left to 1 at the right, y from -1 at the top to 1 at
    // the bottom, depth 0 at the near side and 1 at the far side.
    let [x, y] = [
        2.0 * point[0] / f64::from(width.max(1)) - 1.0,
        2.0 * point[1] / f64::from(height.max(1)) - 1.0,
    ];
    let start = clip_to_stage.transform([x, y, 0.0].into());
    let along = clip_to_stage.transform([x, y, 1.0].into()) - start;
    let mut nearest: Option<(f64, &PickableMesh)> = None;
    for mesh in meshes {
        for triangle in mesh.positions.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2]
                .map(|corner| mesh.world.transform(triangle[corner].map(f64::from).into()));
            let Some(reached) = fraction_along_to(start, along, [a, b, c]) else {
                continue;
            };
            if nearest.is_none_or(|(closest, _)| reached < closest) {
                nearest = Some((reached, mesh));
            }
        }
    }
    nearest.map(|(_, mesh)| mesh)
}

/// How far along the segment from `start` to `start + along` it meets the triangle `corners`,
/// from 0 at `start` to 1 at its end; `None` where it misses (Möller and Trumbore's test).
fn fraction_along_to(start: Vec3d, along: Vec3d, [a, b, c]: [Vec3d; 3]) -> Option<f64> {
    let first_edge = b - a;
    let second_edge = c - a;
    let across = along.cross(second_edge);
    let determinant = first_edge.dot(across);
    if determinant.abs()
        < f64::EPSILON * along.length() * first_edge.length() * second_edge.length()
    {
        return None;
    }
    let from_a = start - a;
    let u = from_a.dot(across) / determinant;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let up = from_a.cross(first_edge);
    let v = along.dot(up) / determinant;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let reached = second_edge.dot(up) / determinant;
    (0.0..=1.0).contains(&reached).then_some(reached)
}
