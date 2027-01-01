// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A drawing's finer meshes again in fewer triangles, each of the corners the mesh has already, so a
//! view draws one that stands far off in the few it can show.
//!
//! Each is told by how far its surface lies from the mesh's own, which a view measures against a
//! pixel where the mesh stands. Edges at which a mesh's texture coordinates or normals part stay
//! parted, as the corners on either side hold different floats.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

use meshopt::{SimplifyOptions, VertexDataAdapter};
use openusd::gf::Vec3f;

use super::vertices_shared::{FRONT, vertex_but_for_the_front};
use super::{FACES_OFFSET, FLOATS_PER_CORNER};
use crate::scene_drawing::DrawnSkin;

/// The fewest triangles a mesh has to be worth drawing in fewer.
const FEWEST_TRIANGLES: usize = 128;

/// How many of its triangles each simpler mesh has at most of the one before it.
const SHARE_KEPT: f64 = 0.5;

/// How many of the one before it a simpler mesh may have and still be worth holding.
const WORTH_HOLDING: f64 = 0.8;

/// The farthest a simpler mesh may lie from its mesh, as a share of half the diagonal of its box.
const FARTHEST_OFF: f32 = 0.05;

/// How much a change of the normal by its whole length counts as, as a share of the mesh's size: a
/// glossy panel that stands 100 pixels across its half shows its normals turned by a degree.
const NORMALS_COUNT: f32 = 0.7;

/// How much a change of the texture coordinates by a whole image counts as, as that share.
const COORDINATES_COUNT: f32 = 0.05;

/// How much a point moved by one joint beside one moved by another counts as, as that share: a
/// point between two joints is as good as gone once they part.
const JOINTS_COUNT: f32 = 0.2;

/// The fields of a corner a simpler mesh keeps close to its mesh's: its normal and its texture
/// coordinates, which follow each other.
const KEPT_CLOSE: Range<usize> = 4..9;

/// The field of a corner that holds its point where a skin moves its mesh.
const POINT_INDEX_OFFSET: usize = FACES_OFFSET + 1;

/// Twice the area of a triangle that covers nothing, as a share of the square of the mesh's size.
const COVERS_NOTHING: f32 = 1e-7;

/// How nearly a corner's front must face as a triangle does to stand for it, as a cosine.
const FACES_ALIKE: f32 = 0.9;

/// One mesh of a drawing in fewer triangles.
#[derive(Debug, Clone, PartialEq)]
pub struct SimplerMesh {
    /// The first corner of the mesh it stands for.
    pub first_corner: usize,
    /// Its own corners, by their place in `SimplerMeshes::vertices`.
    pub corners: Range<usize>,
    /// How far its surface lies from the mesh's, as a share of half the diagonal of its box: what the
    /// simplifier finds of it, which at the worst point is up to 1.7 times as much on a ball.
    pub off: f32,
}

/// The meshes of a drawing in fewer triangles, those of one mesh after each other, each in fewer
/// than the one before it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SimplerMeshes {
    /// The vertex each of their corners is drawn as, three to a triangle.
    pub vertices: Vec<u32>,
    pub meshes: Vec<SimplerMesh>,
}

/// A mesh in fewer triangles: the vertex each corner is drawn as, and how far off the surface lies.
type InFewerTriangles = (Vec<u32>, f32);

/// A mesh to draw in fewer triangles: its corners, and whether it shows either side.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ToSimplify {
    pub(super) corners: Range<usize>,
    pub(super) double_sided: bool,
    /// For each point a skin moves, where the joints that move it lie as `parted_by_their_joints`
    /// places them; empty for a mesh no skin moves.
    pub(super) moved_by: Vec<[f32; 3]>,
}

/// For each point of `skin`, its joints' places, weighted as they move it: each joint stands in a
/// place of its own, so points two joints move lie as far apart as the joints part them.
pub(super) fn parted_by_their_joints(skin: &DrawnSkin) -> Vec<[f32; 3]> {
    // Steps of a sequence that fills a cube evenly, no two joints of a skeleton near each other.
    const STEPS: [f64; 3] = [0.819_172_513_4, 0.671_043_606_7, 0.549_700_477_9];
    (skin.joint_indices.iter().zip(skin.joint_weights.iter()))
        .map(|(joints, weights)| {
            STEPS.map(|step| {
                (joints.iter().zip(weights))
                    .map(|(&joint, weight)| (f64::from(joint) * step).fract() as f32 * weight)
                    .sum()
            })
        })
        .collect()
}

impl SimplerMeshes {
    /// Each of `meshes` whose corners `floats` hold, in fewer triangles where it has many.
    pub(super) fn of(floats: &[f32], meshes: &[ToSimplify]) -> Self {
        let fine: Vec<&ToSimplify> = meshes
            .iter()
            .filter(|mesh| mesh.corners.len() >= 3 * FEWEST_TRIANGLES)
            .collect();
        let next = AtomicUsize::new(0);
        let threads = std::thread::available_parallelism()
            .map_or(1, |threads| threads.get())
            .min(fine.len());
        let mut simplified: Vec<(usize, Vec<InFewerTriangles>)> = std::thread::scope(|scope| {
            let simplifying: Vec<_> = (0..threads)
                .map(|_| {
                    scope.spawn(|| {
                        let mut simplified = Vec::new();
                        while let Some(mesh) = fine.get(next.fetch_add(1, Ordering::Relaxed)) {
                            simplified.push((mesh.corners.start, in_fewer_triangles(floats, mesh)));
                        }
                        simplified
                    })
                })
                .collect();
            simplifying
                .into_iter()
                .flat_map(|thread| thread.join().unwrap_or_default())
                .collect()
        });
        simplified.sort_by_key(|(first_corner, _)| *first_corner);
        let mut all = Self::default();
        for (first_corner, simpler) in simplified {
            for (vertices, off) in simpler {
                let start = all.vertices.len();
                all.vertices.extend(vertices);
                all.meshes.push(SimplerMesh {
                    first_corner,
                    corners: start..all.vertices.len(),
                    off,
                });
            }
        }
        all
    }
}

/// `mesh`, whose corners `floats` hold, in fewer and fewer triangles.
fn in_fewer_triangles(floats: &[f32], mesh: &ToSimplify) -> Vec<InFewerTriangles> {
    let points = PointsOfAMesh::of(floats, mesh);
    let Some(size) = points.half_diagonal() else {
        return Vec::new();
    };
    let Ok(positions) =
        VertexDataAdapter::new(bytes_of(&points.positions), size_of::<[f32; 3]>(), 0)
    else {
        return Vec::new();
    };
    let weights = [
        NORMALS_COUNT * size,
        NORMALS_COUNT * size,
        NORMALS_COUNT * size,
        COORDINATES_COUNT * size,
        COORDINATES_COUNT * size,
        JOINTS_COUNT * size,
        JOINTS_COUNT * size,
        JOINTS_COUNT * size,
    ];
    let mut simpler: Vec<InFewerTriangles> = Vec::new();
    let mesh_drawn = points.corners_that_draw(size);
    let mut drawn_in = mesh_drawn.len();
    loop {
        let wanted = (drawn_in as f64 / 3.0 * SHARE_KEPT) as usize * 3;
        let mut off = 0.0;
        let corners = meshopt::simplify_with_attributes_and_locks(
            &mesh_drawn,
            &positions,
            points.kept_close.as_flattened(),
            &weights,
            size_of_val(&weights),
            &vec![false; points.positions.len()],
            wanted,
            FARTHEST_OFF * size,
            SimplifyOptions::ErrorAbsolute | SimplifyOptions::Prune,
            Some(&mut off),
        );
        if corners.is_empty() || corners.len() as f64 > drawn_in as f64 * WORTH_HOLDING {
            return simpler;
        }
        drawn_in = corners.len();
        let ordered = meshopt::optimize_vertex_cache(&corners, points.positions.len());
        simpler.push((points.as_vertices(&ordered), off / size));
        if corners.len() > wanted {
            // As few as it may be within how far off it may lie.
            return simpler;
        }
    }
}

/// The points of a mesh: one for all its corners that differ in nothing but their triangles' fronts.
struct PointsOfAMesh<'floats> {
    floats: &'floats [f32],
    /// The point each corner is at.
    corners: Vec<u32>,
    positions: Vec<[f32; 3]>,
    /// What each holds of `KEPT_CLOSE`, then where its joints lie.
    kept_close: Vec<[f32; 8]>,
    /// The corners at each point, as vertices of the drawing: all at the first point, then all at
    /// the next, and where those of each start.
    vertices: Vec<u32>,
    vertices_start: Vec<u32>,
    /// Whether the fragment stage reads the front its corners hold.
    reads_the_front: bool,
}

impl<'floats> PointsOfAMesh<'floats> {
    fn of(floats: &'floats [f32], mesh: &ToSimplify) -> Self {
        let first_corner = mesh.corners.start;
        let vertex_of = vertex_but_for_the_front(floats, mesh.corners.clone());
        let mut point_of = vec![0_u32; vertex_of.len()];
        let mut counts: Vec<u32> = Vec::new();
        let (mut positions, mut kept_close) = (Vec::new(), Vec::new());
        let mut corners = Vec::with_capacity(vertex_of.len());
        for (at, &vertex) in vertex_of.iter().enumerate() {
            let first_at = vertex as usize - first_corner;
            if first_at == at {
                point_of[at] = positions.len() as u32;
                let held = &floats[vertex as usize * FLOATS_PER_CORNER..][..FLOATS_PER_CORNER];
                positions.push([held[0], held[1], held[2]]);
                let joints = (mesh.moved_by.get(held[POINT_INDEX_OFFSET] as usize))
                    .copied()
                    .unwrap_or_default();
                kept_close.push(std::array::from_fn(|field| {
                    let of_the_corner = held[KEPT_CLOSE].get(field).copied();
                    of_the_corner.unwrap_or_else(|| joints[field - KEPT_CLOSE.len()])
                }));
                counts.push(0);
            }
            let point = point_of[first_at];
            counts[point as usize] += 1;
            corners.push(point);
        }
        let mut vertices_start = Vec::with_capacity(counts.len() + 1);
        let mut total = 0;
        vertices_start.push(0);
        for count in &counts {
            total += count;
            vertices_start.push(total);
        }
        let mut next: Vec<u32> = vertices_start.clone();
        let mut vertices = vec![0; corners.len()];
        for (at, &point) in corners.iter().enumerate() {
            let place = &mut next[point as usize];
            vertices[*place as usize] = (first_corner + at) as u32;
            *place += 1;
        }
        Self {
            floats,
            corners,
            positions,
            kept_close,
            vertices,
            vertices_start,
            reads_the_front: !mesh.double_sided,
        }
    }

    /// Half the diagonal of the box its points fill; `None` where that is nothing, or no number.
    fn half_diagonal(&self) -> Option<f32> {
        let widths: [f32; 3] = std::array::from_fn(|axis| {
            let along = || self.positions.iter().map(|position| position[axis]);
            along().fold(f32::MIN, f32::max) - along().fold(f32::MAX, f32::min)
        });
        let half = widths.iter().map(|width| width * width).sum::<f32>().sqrt() / 2.0;
        (half.is_finite() && half > 0.0).then_some(half)
    }

    /// Its corners without the triangles that cover nothing beside its `size`, as those at the ends of
    /// a ball: they draw nothing, and the simplifier folds their neighbors over them.
    fn corners_that_draw(&self, size: f32) -> Vec<u32> {
        let covers_something = |triangle: &&[u32; 3]| {
            let facing = self.facing(**triangle) * (1.0 / (size * size));
            facing.dot(facing).sqrt() > COVERS_NOTHING
        };
        (self.corners.as_chunks::<3>().0.iter())
            .filter(covers_something)
            .flatten()
            .copied()
            .collect()
    }

    /// The way `triangle` faces, as long as twice the area it covers.
    fn facing(&self, triangle: [u32; 3]) -> Vec3f {
        let [a, b, c] = triangle.map(|point| Vec3f::from(self.positions[point as usize]));
        (b - a).cross(c - a)
    }

    /// The vertices of the drawing at `point`.
    fn vertices_at(&self, point: u32) -> &[u32] {
        let point = point as usize;
        &self.vertices[self.vertices_start[point] as usize..self.vertices_start[point + 1] as usize]
    }

    /// `corners`, three points to a triangle, as vertices of the drawing. Where the front is read,
    /// each triangle starts at the corner that holds a front facing most as it does.
    fn as_vertices(&self, corners: &[u32]) -> Vec<u32> {
        let first_at = |point: u32| self.vertices_at(point)[0];
        let mut vertices = Vec::with_capacity(corners.len());
        for &triangle in corners.as_chunks::<3>().0 {
            if !self.reads_the_front {
                vertices.extend(triangle.map(first_at));
                continue;
            }
            let (starts_at, first) = self.corner_facing_as(triangle);
            vertices.extend([
                first,
                first_at(triangle[(starts_at + 1) % 3]),
                first_at(triangle[(starts_at + 2) % 3]),
            ]);
        }
        vertices
    }

    /// Which corner of `triangle` holds a front facing nearly as it does, or the most of any, and
    /// the vertex holding it.
    fn corner_facing_as(&self, triangle: [u32; 3]) -> (usize, u32) {
        let facing = self.facing(triangle);
        let length = facing.dot(facing).sqrt();
        let (mut nearest, mut most) = ((0, self.vertices_at(triangle[0])[0]), f32::MIN);
        for (at, &point) in triangle.iter().enumerate() {
            for &vertex in self.vertices_at(point) {
                let front = &self.floats[vertex as usize * FLOATS_PER_CORNER..][FRONT];
                let front = Vec3f::from([front[0], front[1], front[2]]);
                let front_length = front.dot(front).sqrt();
                if front_length == 0.0 {
                    continue;
                }
                let alike = facing.dot(front) / front_length;
                if alike > most {
                    (nearest, most) = ((at, vertex), alike);
                }
                if alike >= FACES_ALIKE * length {
                    return (at, vertex);
                }
            }
        }
        nearest
    }
}

/// `positions` as the bytes the simplifier reads them from.
fn bytes_of(positions: &[[f32; 3]]) -> &[u8] {
    meshopt::typed_to_bytes(positions)
}
