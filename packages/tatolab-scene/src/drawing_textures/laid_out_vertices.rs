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

use super::displaced_surfaces::{
    Displacement, DividedCorners, displacements, divided_corners, edges_of_the_moved_meshes,
    front_of,
};
use super::glow_a_light_stands_on::MiddlesOfTriangles;
use super::posed_meshes::PosedCorners;
use super::simpler_meshes::{SimplerMeshes, ToSimplify, parted_by_their_joints};
use super::vertices_shared::{Shares, vertex_of_each_corner};
use super::{DrawnGridKind, FLOATS_PER_CORNER, Texel, corner_count, faces_drawn, is_see_through};
use crate::scene_drawing::{CornersReadFor, DrawnMesh, SceneDrawing, UpAxis};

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

/// One drawn grid as its corners are laid out: its prim's path, which part of it, its kind, and
/// whether it is drawn see-through, which lays out a double-sided mesh's corners twice and a
/// card's once.
#[derive(Debug, Clone, PartialEq)]
struct LaidOutGrid {
    path: String,
    part: usize,
    kind: Discriminant<DrawnGridKind>,
    see_through: bool,
    /// Whether it shows either side, as its corners then share more vertices.
    double_sided: bool,
    /// What its corners take from its material.
    read_for: CornersReadFor,
    /// How it is divided for its material's height map.
    displacement: Option<Displacement>,
}

impl VertexLayout {
    /// What `drawing`'s vertices are laid out from when it draws `drawn` in that order, the
    /// grids from `first_see_through` on see-through, or `None` for a drawing of no stage's
    /// geometry, whose vertices no other drawing keeps.
    fn of(
        drawing: &SceneDrawing,
        drawn: &[&(&DrawnMesh, DrawnGridKind)],
        first_see_through: usize,
        displacements: &[Option<Displacement>],
    ) -> Option<Self> {
        Some(Self {
            geometry_generation: drawing.geometry_generation?,
            up_axis: drawing.up_axis,
            card_heights: drawing.cards.iter().map(|card| card.height).collect(),
            grids: drawn
                .iter()
                .zip(displacements)
                .enumerate()
                .map(|(index, ((mesh, kind), displacement))| LaidOutGrid {
                    path: mesh.path.clone(),
                    part: mesh.part,
                    kind: std::mem::discriminant(kind),
                    see_through: index >= first_see_through,
                    double_sided: mesh.double_sided,
                    read_for: CornersReadFor::of(
                        mesh.material.and_then(|index| drawing.materials.get(index)),
                    ),
                    displacement: *displacement,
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
    /// What the box they fill in a pose is found from, for a mesh a skin or blend shapes move.
    pub(super) posed: Option<PosedCorners>,
    /// How thick it is, as a share of its box's narrowest width.
    pub(super) thickness_within: f64,
    /// How it is divided for its material's height map, which its corners are moved by.
    pub(super) displacement: Option<Displacement>,
    /// Where its corners' second texture coordinates start in `Vertices::second_coordinates`, for
    /// one whose material reads a second set.
    pub(super) second_coordinates_at: Option<usize>,
    /// Where its triangles are, for the lights that may stand on one that glows.
    pub(super) middles: MiddlesOfTriangles,
}

/// A drawing's vertices, with a number no other vertices have, the same as the drawing before's
/// when this drawing kept them, so a reader that uploaded those need not upload them again.
#[derive(Debug, Clone, PartialEq)]
pub struct Vertices {
    /// Every corner's floats, `FLOATS_PER_CORNER` to a corner, three corners to a triangle.
    pub floats: Vec<f32>,
    /// The vertex each corner is drawn as, by its index: the first corner that holds the same.
    pub vertex_of_each_corner: Vec<u32>,
    /// The meshes of many triangles again in fewer, but those drawn see-through, whose triangles lie
    /// over each other in order, those read by their corners' indices, and those whose points stand
    /// apart only once a height map, blend shapes or the picture's face move them.
    pub simpler: SimplerMeshes,
    /// The meshes `simpler` is of.
    simplified: Vec<ToSimplify>,
    pub generation: u64,
    /// The second texture coordinates of the grids whose materials read a second set, which few do:
    /// two corners to a texel, in the order the grid's corners are laid out.
    pub(super) second_coordinates: Arc<[Texel]>,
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
        let displacements = displacements(drawing, drawn, first_see_through);
        let layout = VertexLayout::of(drawing, drawn, first_see_through, &displacements);
        if let Some(earlier) = &earlier
            && layout.is_some()
            && earlier.laid_out_from == layout
        {
            return Arc::clone(earlier);
        }
        let edges = edges_of_the_moved_meshes(drawn, &displacements);
        let mut floats = Vec::with_capacity(corner_count(drawing) * FLOATS_PER_CORNER);
        let mut second_coordinates: Vec<Texel> = Vec::new();
        let mut grids = Vec::with_capacity(drawn.len());
        for (mesh_index, (&&(mesh, kind), displacement)) in
            drawn.iter().zip(displacements).enumerate()
        {
            let first_corner = floats.len() / FLOATS_PER_CORNER;
            let faces = faces_drawn(mesh, kind, mesh_index >= first_see_through);
            let divided = displacement
                .as_ref()
                .zip(edges.get(mesh.path.as_str()))
                .map(|(displacement, edges)| divided_corners(mesh, displacement, edges));
            let local_bounds =
                lay_out_corners(&mut floats, mesh, mesh_index, faces, divided.as_ref());
            let second_coordinates_at = mesh.second_texture_coordinates.as_ref().map(|second| {
                let at = second_coordinates.len();
                let of_one_layout = divided
                    .as_ref()
                    .map_or(&**second, |divided| &divided.second_texture_coordinates);
                lay_out_two_to_a_texel(&mut second_coordinates, &of_one_layout.repeat(faces.len()));
                at
            });
            grids.push(GridCorners {
                corners: first_corner..floats.len() / FLOATS_PER_CORNER,
                local_bounds,
                posed: PosedCorners::of(mesh),
                thickness_within: thickness_within(&local_bounds, &mesh.positions),
                displacement,
                second_coordinates_at,
                middles: MiddlesOfTriangles::default(),
            });
        }
        let shared = grids.iter().zip(drawn).map(|(grid, (mesh, _))| {
            let shares = if grid.second_coordinates_at.is_some() {
                // Read by the corner's index.
                Shares::Nothing
            } else if mesh.double_sided {
                Shares::AllButTheFront
            } else {
                Shares::AllButTheFirstCornersFront
            };
            (grid.corners.clone(), shares)
        });
        let vertex_of_each_corner = vertex_of_each_corner(&floats, shared);
        let to_simplify: Vec<ToSimplify> = (grids.iter().zip(drawn).enumerate())
            .filter(|(index, (grid, (mesh, kind)))| {
                *index < first_see_through
                    && matches!(kind, DrawnGridKind::Mesh)
                    && mesh.blend_shapes.is_none()
                    && grid.second_coordinates_at.is_none()
                    && grid.displacement.is_none()
            })
            .map(|(_, (grid, (mesh, _)))| ToSimplify {
                corners: grid.corners.clone(),
                double_sided: mesh.double_sided,
                moved_by: (mesh.skin.as_ref()).map_or_else(Vec::new, parted_by_their_joints),
            })
            .collect();
        let (generation, simpler) = match earlier {
            Some(earlier)
                if earlier.vertex_of_each_corner == vertex_of_each_corner
                    && earlier.simplified == to_simplify
                    && earlier.floats == floats =>
            {
                (earlier.generation, earlier.simpler.clone())
            }
            _ => (
                VERTICES_LAID_OUT.fetch_add(1, Ordering::Relaxed),
                SimplerMeshes::of(&floats, &to_simplify),
            ),
        };
        Arc::new(Self {
            floats,
            vertex_of_each_corner,
            simpler,
            simplified: to_simplify,
            generation,
            second_coordinates: second_coordinates.into(),
            grids,
            laid_out_from: layout,
        })
    }
}

/// How many corners `mesh`, one of `drawing`'s, is laid out as.
pub(super) fn mesh_corner_count(drawing: &SceneDrawing, mesh: &DrawnMesh) -> usize {
    mesh.positions.len()
        * faces_drawn(mesh, DrawnGridKind::Mesh, is_see_through(drawing, mesh)).len()
}

/// How many texels the second texture coordinates of `mesh`, one of `drawing`'s, take, before a
/// height map divides it.
pub(crate) fn second_coordinate_texels_of(drawing: &SceneDrawing, mesh: &DrawnMesh) -> usize {
    match mesh.second_texture_coordinates {
        Some(_) => mesh_corner_count(drawing, mesh).div_ceil(2),
        None => 0,
    }
}

/// How many triangles `mesh`, one of `drawing`'s, is laid out as.
pub(crate) fn triangles_laid_out(drawing: &SceneDrawing, mesh: &DrawnMesh) -> usize {
    mesh_corner_count(drawing, mesh) / 3
}

/// How many triangles `drawing` is laid out as.
pub(crate) fn triangle_count(drawing: &SceneDrawing) -> usize {
    corner_count(drawing) / 3
}

/// Lay out the texture coordinates `corners` onto `texels`, two corners to a texel, the last beside
/// zeros where they are odd in number.
fn lay_out_two_to_a_texel(texels: &mut Vec<Texel>, corners: &[[f32; 2]]) {
    texels.extend(corners.chunks(2).map(|pair| {
        let [s, t] = pair[0];
        let [next_s, next_t] = pair.get(1).copied().unwrap_or_default();
        [s, t, next_s, next_t]
    }));
}

/// Lay out `mesh`'s corners onto `floats` as the mesh at `mesh_index`, once for each of the
/// `faces_to_draw` and `divided` for its height map where one moves it, and say the box its corners
/// fill in its own space.
fn lay_out_corners(
    floats: &mut Vec<f32>,
    mesh: &DrawnMesh,
    mesh_index: usize,
    faces_to_draw: &[f32],
    divided: Option<&DividedCorners>,
) -> Range3d {
    let (positions, normals, coordinates, tangents) = match divided {
        Some(divided) => (
            divided.positions.as_slice(),
            divided.normals.as_slice(),
            divided.texture_coordinates.as_slice(),
            divided.tangents.as_slice(),
        ),
        None => (
            &*mesh.positions,
            &*mesh.normals,
            &*mesh.texture_coordinates,
            &*mesh.tangents,
        ),
    };
    // The point of its mesh each corner is at where a skin or blend shapes move it, the way a corner
    // its heights move goes, or 0, so corners of two points that hold the same are one vertex.
    let points: &[u32] = match divided {
        Some(DividedCorners { moved_along, .. }) => moved_along,
        None if mesh.skin.is_some() || mesh.blend_shapes.is_some() => &mesh.corner_points,
        None => &[],
    };
    let mut local_bounds = Range3d::EMPTY;
    for (layout, &faces) in faces_to_draw.iter().enumerate() {
        let mut points = points.iter();
        for (index, (((triangle, normals), coordinates), tangents)) in positions
            .as_chunks::<3>()
            .0
            .iter()
            .zip(normals.as_chunks::<3>().0)
            .zip(coordinates.as_chunks::<3>().0)
            .zip(tangents.as_chunks::<3>().0)
            .enumerate()
        {
            // Each triangle's corners wind counter-clockwise around its front in the mesh's own
            // space, so the normal of that front is the same for all three.
            let front = match divided {
                Some(divided) => divided.fronts[index],
                None => front_of(triangle),
            };
            for (((position, normal), coordinates), tangent) in
                triangle.iter().zip(normals).zip(coordinates).zip(tangents)
            {
                floats.extend(position);
                floats.push(mesh_index as f32);
                floats.extend(normal);
                floats.extend(coordinates);
                floats.extend(front);
                floats.push(faces);
                floats.push(points.next().copied().unwrap_or_default() as f32);
                floats.extend(tangent);
                if layout == 0 {
                    local_bounds.extend_by(position.map(f64::from).into());
                }
            }
        }
    }
    local_bounds
}

/// How thick a thing is at most to be a sheet, as a share of how far its corners reach.
const FLAT_WITHIN: f64 = 1e-4;

/// How thick the thing whose triangles' corners are `positions` is, as a share of the narrowest
/// width of `bounds`, its box: its width across its largest triangle where that is less, as it is
/// for a pane that leans within its box, and 0 for a sheet, whose corners all lie in one plane.
fn thickness_within(bounds: &Range3d, positions: &[[f32; 3]]) -> f64 {
    let at = |corner: &[f32; 3]| Vec3d::from(corner.map(f64::from));
    let largest = positions
        .as_chunks::<3>()
        .0
        .iter()
        .map(|[a, b, c]| (at(a), (at(b) - at(a)).cross(at(c) - at(a))))
        .max_by(|(_, one), (_, other)| one.dot(*one).total_cmp(&other.dot(*other)));
    let Some((through, normal)) = largest else {
        return 0.0;
    };
    let length = normal.dot(normal).sqrt();
    if length == 0.0 {
        return 0.0;
    }
    let (mut reach, mut before, mut behind) = (0.0_f64, 0.0_f64, 0.0_f64);
    for corner in positions {
        let away = at(corner) - through;
        let off = away.dot(normal) / length;
        reach = reach.max(away.dot(away).sqrt());
        before = before.max(off);
        behind = behind.min(off);
    }
    let across = before - behind;
    let (min, max) = (bounds.min(), bounds.max());
    let narrowest = (max.x - min.x).min(max.y - min.y).min(max.z - min.z);
    if across <= FLAT_WITHIN * reach || narrowest <= 0.0 {
        0.0
    } else {
        (across / narrowest).min(1.0)
    }
}

/// How wide `bounds` is along each axis, in the texel's first three floats, 0 where it is empty,
/// and in the fourth `thickness_within` it.
pub(super) fn extents_texel(bounds: &Range3d, thickness_within: f64) -> Texel {
    if bounds.is_empty() {
        return [0.0; 4];
    }
    let (min, max) = (bounds.min(), bounds.max());
    [
        max.x - min.x,
        max.y - min.y,
        max.z - min.z,
        thickness_within,
    ]
    .map(|extent| extent as f32)
}
