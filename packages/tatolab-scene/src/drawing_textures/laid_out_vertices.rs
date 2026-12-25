// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A drawing's vertices, laid out once for a stage's geometry and the grids it draws, and kept by
//! every drawing after it that draws the same grids of the same geometry: a drawing that only
//! moves, weighs or poses its meshes lays out its records alone, as each corner sits in its
//! mesh's own space and the shaders place it.

use std::mem::Discriminant;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use openusd::gf::{Range3d, Vec3d};

use super::{DrawnGridKind, FLOATS_PER_CORNER, Texel, corner_count, faces_drawn};
use crate::scene_drawing::{DrawnMesh, SceneDrawing, UpAxis};

/// What a drawing's vertices are laid out from beyond the corners of its stage's geometry: the
/// generation of that geometry, the stage's up axis and its cards' heights, which shape the
/// cards' grids, and each grid in the order it is drawn.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct VertexLayout {
    geometry_generation: u64,
    up_axis: UpAxis,
    card_heights: Vec<f32>,
    grids: Vec<LaidOutGrid>,
}

/// One drawn grid as its corners are laid out: its prim's path, its kind, and whether it is
/// drawn see-through, which lays out a double-sided mesh's corners twice and a card's once.
#[derive(Debug, Clone, PartialEq)]
struct LaidOutGrid {
    path: String,
    kind: Discriminant<DrawnGridKind>,
    see_through: bool,
}

impl VertexLayout {
    /// What `drawing`'s vertices are laid out from when it draws `drawn` in that order, the
    /// grids from `first_see_through` on see-through, or `None` for a drawing of no stage's
    /// geometry, whose vertices no other drawing keeps.
    fn of(
        drawing: &SceneDrawing,
        drawn: &[&(&DrawnMesh, DrawnGridKind)],
        first_see_through: usize,
    ) -> Option<Self> {
        Some(Self {
            geometry_generation: drawing.geometry_generation?,
            up_axis: drawing.up_axis,
            card_heights: drawing.cards.iter().map(|card| card.height).collect(),
            grids: drawn
                .iter()
                .enumerate()
                .map(|(index, (mesh, kind))| LaidOutGrid {
                    path: mesh.path.clone(),
                    kind: std::mem::discriminant(kind),
                    see_through: index >= first_see_through,
                })
                .collect(),
        })
    }
}

/// Where one drawn grid's corners are in the vertices, and the box they fill in its own space.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct GridCorners {
    /// Its corners, by their index in the vertices.
    pub(super) corners: Range<usize>,
    /// The box its corners fill in its own space, which its transform places to frame the
    /// scene and to order the see-through meshes.
    pub(super) local_bounds: Range3d,
    /// Whether its corners all lie in one plane, however that is turned in its own space.
    pub(super) flat: bool,
}

/// A drawing's vertices, with a number no other vertices have, the same as the drawing before's
/// when this drawing kept them, so a reader that uploaded those need not upload them again.
#[derive(Debug, Clone, PartialEq)]
pub struct Vertices {
    /// Every corner's floats, `FLOATS_PER_CORNER` to a corner, three corners to a triangle.
    pub floats: Vec<f32>,
    pub generation: u64,
    /// Each drawn grid's corners, by the index its corners name.
    pub(super) grids: Vec<GridCorners>,
    /// What they were laid out from, which a drawing laid out from the same keeps them for.
    laid_out_from: Option<VertexLayout>,
}

/// How many vertices have been laid out, which numbers the next.
static VERTICES_LAID_OUT: AtomicU64 = AtomicU64::new(0);

impl Vertices {
    /// How many corners they hold.
    pub fn corner_count(&self) -> usize {
        self.floats.len() / FLOATS_PER_CORNER
    }

    /// The vertices of `drawing` drawing `drawn` in that order, the grids from
    /// `first_see_through` on see-through: `earlier` when it was laid out from the same, or
    /// laid out again, keeping `earlier`'s number when they hold the same floats, as after an
    /// edit that may have changed the geometry but did not.
    pub(super) fn of_or_kept(
        drawing: &SceneDrawing,
        drawn: &[&(&DrawnMesh, DrawnGridKind)],
        first_see_through: usize,
        earlier: Option<Arc<Self>>,
    ) -> Arc<Self> {
        let layout = VertexLayout::of(drawing, drawn, first_see_through);
        if let Some(earlier) = &earlier
            && layout.is_some()
            && earlier.laid_out_from == layout
        {
            return Arc::clone(earlier);
        }
        let mut floats = Vec::with_capacity(corner_count(drawing) * FLOATS_PER_CORNER);
        let mut grids = Vec::with_capacity(drawn.len());
        for (mesh_index, &&(mesh, kind)) in drawn.iter().enumerate() {
            let first_corner = floats.len() / FLOATS_PER_CORNER;
            let local_bounds = lay_out_corners(
                &mut floats,
                mesh,
                kind,
                mesh_index,
                mesh_index >= first_see_through,
            );
            grids.push(GridCorners {
                corners: first_corner..floats.len() / FLOATS_PER_CORNER,
                local_bounds,
                flat: lies_in_a_plane(&mesh.positions),
            });
        }
        let generation = match earlier {
            Some(earlier) if earlier.floats == floats => earlier.generation,
            _ => VERTICES_LAID_OUT.fetch_add(1, Ordering::Relaxed),
        };
        Arc::new(Self {
            floats,
            generation,
            grids,
            laid_out_from: layout,
        })
    }
}

/// Lay out `mesh`'s corners, a grid of `kind`, onto `floats` as the mesh at `mesh_index`, as
/// `faces_drawn` lays out a grid `drawn_see_through`, and say the box its corners fill in its own
/// space.
fn lay_out_corners(
    floats: &mut Vec<f32>,
    mesh: &DrawnMesh,
    kind: DrawnGridKind,
    mesh_index: usize,
    drawn_see_through: bool,
) -> Range3d {
    let mut local_bounds = Range3d::EMPTY;
    for (layout, &faces) in faces_drawn(mesh, kind, drawn_see_through)
        .iter()
        .enumerate()
    {
        let mut corner_points = mesh.corner_points.iter();
        // Each triangle's corners wind counter-clockwise around its front in the mesh's own
        // space, so the normal of that front is the same for all three.
        for (((triangle, normals), coordinates), tangents) in mesh
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .zip(mesh.normals.as_chunks::<3>().0)
            .zip(mesh.texture_coordinates.as_chunks::<3>().0)
            .zip(mesh.tangents.as_chunks::<3>().0)
        {
            let [a, b, c] = triangle.map(|corner| Vec3d::from(corner.map(f64::from)));
            let front = <[f64; 3]>::from((b - a).cross(c - a)).map(|axis| axis as f32);
            for (((position, normal), coordinates), tangent) in
                triangle.iter().zip(normals).zip(coordinates).zip(tangents)
            {
                floats.extend(position);
                floats.push(mesh_index as f32);
                floats.extend(normal);
                floats.extend(coordinates);
                floats.extend(front);
                floats.push(faces);
                floats.push(corner_points.next().copied().unwrap_or_default() as f32);
                floats.extend(tangent);
                if layout == 0 {
                    local_bounds.extend_by(position.map(f64::from).into());
                }
            }
        }
    }
    local_bounds
}

/// How far off a plane a corner may be and still lie in it, as a share of how far the corners reach.
const FLAT_WITHIN: f64 = 1e-4;

/// Whether `positions` all lie in one plane, that of the largest triangle among them.
fn lies_in_a_plane(positions: &[[f32; 3]]) -> bool {
    let at = |corner: &[f32; 3]| Vec3d::from(corner.map(f64::from));
    let largest = positions
        .as_chunks::<3>()
        .0
        .iter()
        .map(|[a, b, c]| (at(a), (at(b) - at(a)).cross(at(c) - at(a))))
        .max_by(|(_, one), (_, other)| one.dot(*one).total_cmp(&other.dot(*other)));
    let Some((through, normal)) = largest else {
        return true;
    };
    let (mut reach, mut off) = (0.0_f64, 0.0_f64);
    for corner in positions {
        let away = at(corner) - through;
        reach = reach.max(away.dot(away).sqrt());
        off = off.max(away.dot(normal).abs());
    }
    off <= FLAT_WITHIN * reach * normal.dot(normal).sqrt()
}

/// How wide `bounds` is along each axis, in the texel's first three floats, 0 where it is empty,
/// and in the fourth 1 where what fills it is `flat`.
pub(super) fn extents_texel(bounds: &Range3d, flat: bool) -> Texel {
    if bounds.is_empty() {
        return [0.0; 4];
    }
    let (min, max) = (bounds.min(), bounds.max());
    let flat = if flat { 1.0 } else { 0.0 };
    [max.x - min.x, max.y - min.y, max.z - min.z, flat].map(|extent| extent as f32)
}
