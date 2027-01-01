// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The meshes a material's height map moves: each triangle divided until a side of its parts
//! spans a few of the map's texels, so the vertex stage has a corner to move for each bump, and the
//! way each corner is moved. The corners are laid out where the flat surface has them; the vertex
//! stage reads the map and moves them, so a height map read higher or lower lays out nothing again.
//!
//! Triangles that share an edge divide it into the same points, each moved the same way by both, so
//! the moved surface has no cracks: along the mean of the normals the triangles have there, and not
//! at all where their texture coordinates read other parts of the map.

use std::collections::HashMap;

use openusd::gf::Vec3d;

use super::{DrawnGridKind, MOST_IMAGES, MOST_TRIANGLES, faces_drawn};
use crate::scene_drawing::{DrawnMesh, SceneDrawing, SurfaceHeights};

/// The most triangles the height maps of a drawing divide its meshes into: 108 MB of vertices.
pub(super) const MOST_DISPLACED_TRIANGLES: usize = 500_000;

/// How many texels of a height map the side of a divided triangle spans at the least, which is as
/// fine as its bumps are.
const FEWEST_TEXELS_A_SIDE: f32 = 2.0;

/// How much wider the parts are made at a time until few enough of them are left.
const WIDENED_BY: f32 = 1.25;

/// The most parts an edge is divided into.
const MOST_PARTS_OF_AN_EDGE: usize = 1024;

/// How many times as wide as its heights reach a part may be, for moving its corners to show
/// anything the drawing of the heights within each pixel does not.
const WIDEST_PART_FOR_ITS_HEIGHTS: f64 = 8.0;

/// The least cosine between a corner's normal and the first corner's in a mesh that counts as flat.
const FLAT_WITHIN_COSINE: f32 = 0.999;

/// How far apart two reads of a map may be, in texels of it, and be of one place.
const THE_SAME_PLACE_WITHIN: f32 = 0.25;

/// How many steps each half of a packed direction takes.
const DIRECTION_STEPS: f32 = 4095.0;

/// How a mesh its material's height map moves is divided.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Displacement {
    /// How many texels of the height map the side of a divided triangle spans.
    pub(super) texels_a_side: f32,
    /// The height map's texels across and down a unit of the mesh's texture coordinates.
    texels: [f32; 2],
    /// The map's texels across and down one repeat of it.
    size: [f32; 2],
    /// The index of the first drawn grid of the same mesh whose material has the same heights: the
    /// parts of a mesh, each with a material of its own, move an edge they share alike where it is
    /// the same.
    moves_like: usize,
}

impl Displacement {
    /// How many parts the edge from `a` to `b`, in texture coordinates, is divided into.
    fn parts(&self, a: [f32; 2], b: [f32; 2]) -> usize {
        ((self.texels_along(a, b) / self.texels_a_side).ceil() as usize)
            .clamp(1, MOST_PARTS_OF_AN_EDGE)
    }

    fn texels_along(&self, a: [f32; 2], b: [f32; 2]) -> f32 {
        ((b[0] - a[0]) * self.texels[0]).hypot((b[1] - a[1]) * self.texels[1])
    }

    /// The texel read at the texture coordinates `at`, counted over the map's repeats.
    fn texel_at(&self, at: [f32; 2]) -> [f32; 2] {
        [at[0] * self.texels[0], at[1] * self.texels[1]]
    }

    /// Whether the texels `one` and `other` are of one place of the map, which repeats.
    fn is_one_place(&self, one: [f32; 2], other: [f32; 2]) -> bool {
        (0..2).all(|axis| {
            let apart = one[axis] - other[axis];
            let repeats = (apart / self.size[axis]).round();
            (apart - repeats * self.size[axis]).abs() <= THE_SAME_PLACE_WITHIN
        })
    }

    /// How many triangles `mesh` is divided into.
    fn triangles_of(&self, mesh: &DrawnMesh) -> usize {
        mesh.texture_coordinates
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[a, b, c]| {
                let parts = self.parts(a, b).max(self.parts(b, c)).max(self.parts(c, a));
                parts * parts
            })
            .sum()
    }
}

/// Whether heights move grids of `kind`.
fn heights_may_move(kind: DrawnGridKind) -> bool {
    matches!(kind, DrawnGridKind::Mesh | DrawnGridKind::Instanced { .. })
}

/// The heights of the material of `mesh`, a grid of `kind`, where they move its corners: not those
/// of a mesh blend shapes or joints move, whose divided corners would be no points of it.
pub(super) fn heights_moving(
    drawing: &SceneDrawing,
    mesh: &DrawnMesh,
    kind: DrawnGridKind,
) -> Option<SurfaceHeights> {
    if !heights_may_move(kind) || mesh.blend_shapes.is_some() || mesh.skin.is_some() {
        return None;
    }
    drawing
        .materials
        .get(mesh.material?)?
        .heights()
        .filter(|heights| heights.scale != 0.0 && heights.texture < MOST_IMAGES)
}

/// How each of the grids `drawn` is divided for the heights that move it, `None` for one none
/// move, and for one so large for its heights that the parts it could be divided into would show
/// none of them. The grids from `first_see_through` on are drawn see-through.
///
/// Where the maps ask for more triangles than there may be, flat meshes give theirs up first, as
/// far as their heights still show: the drawing of the heights within each pixel shows theirs but
/// at their borders, while a curved mesh has an outline from everywhere.
pub(super) fn displacements(
    drawing: &SceneDrawing,
    drawn: &[&(&DrawnMesh, DrawnGridKind)],
    first_see_through: usize,
) -> Vec<Option<Displacement>> {
    // How many times the triangles of each are laid out.
    let times: Vec<usize> = drawn
        .iter()
        .enumerate()
        .map(|(index, (mesh, kind))| faces_drawn(mesh, *kind, index >= first_see_through).len())
        .collect();
    let mut heights_of_each_mesh: HashMap<&str, Vec<(SurfaceHeights, usize)>> = HashMap::new();
    let mut divided: Vec<Option<Displacement>> = drawn
        .iter()
        .enumerate()
        .map(|(index, &&(mesh, kind))| {
            let heights = heights_moving(drawing, mesh, kind)?;
            let map = drawing.textures.get(heights.texture)?;
            let of_its_mesh = heights_of_each_mesh.entry(&mesh.path).or_default();
            let alike = of_its_mesh.iter().find(|(held, _)| *held == heights);
            let moves_like = alike.map_or(index, |&(_, first)| first);
            if moves_like == index {
                of_its_mesh.push((heights, index));
            }
            Some(Displacement {
                texels_a_side: FEWEST_TEXELS_A_SIDE,
                texels: [
                    heights.tiling[0] * map.width as f32,
                    heights.tiling[1] * map.height as f32,
                ],
                size: [map.width as f32, map.height as f32],
                moves_like,
            })
        })
        .collect();
    let laid_out = |((mesh, _), times): (&&(&DrawnMesh, DrawnGridKind), &usize)| {
        mesh.positions.len() / 3 * times
    };
    let undivided: usize = drawn.iter().zip(&times).map(laid_out).sum();
    let moved: usize = drawn
        .iter()
        .zip(&times)
        .zip(&divided)
        .filter(|(_, displacement)| displacement.is_some())
        .map(|(grid, _)| laid_out(grid))
        .sum();
    if moved == 0 {
        return divided;
    }
    // A mesh finer than its height map is moved as it is, however many triangles it has.
    let most = moved.max(MOST_DISPLACED_TRIANGLES.min(MOST_TRIANGLES.saturating_sub(undivided)));
    let triangles = |divided: &[Option<Displacement>]| -> usize {
        drawn
            .iter()
            .zip(&times)
            .zip(divided)
            .filter_map(|(((mesh, _), times), displacement)| {
                Some(displacement.as_ref()?.triangles_of(mesh) * times)
            })
            .sum()
    };
    let widenings: Vec<Option<Widening>> = drawn
        .iter()
        .zip(&divided)
        .map(|(&&(mesh, kind), displacement)| {
            let heights = heights_moving(drawing, mesh, kind)?;
            Some(Widening {
                is_flat: is_flat(mesh),
                widest: widest_that_shows(displacement.as_ref()?, mesh, &heights),
            })
        })
        .collect();
    while triangles(&divided) > most {
        widen_those_that_lose_least(&mut divided, &widenings);
    }
    for (displacement, widening) in divided.iter_mut().zip(&widenings) {
        displacement.take_if(|displacement| {
            !widening
                .as_ref()
                .is_some_and(|widening| widening.shows_at(displacement.texels_a_side))
        });
    }
    divided
}

/// What decides when a mesh's parts are made wider.
#[derive(Debug, Clone, Copy)]
struct Widening {
    is_flat: bool,
    /// The most texels of its height map a side of its parts may span and still show the heights.
    widest: f32,
}

impl Widening {
    /// False for a map read at one point, whose widest is not a number.
    fn shows_at(&self, texels_a_side: f32) -> bool {
        texels_a_side <= self.widest
    }
}

/// Makes the parts of the flat meshes a step wider, or of the curved ones once every flat
/// one's are as wide as still shows its heights, or of them all once every one's are.
fn widen_those_that_lose_least(
    divided: &mut [Option<Displacement>],
    widenings: &[Option<Widening>],
) {
    let shows_wider = |(displacement, widening): (&Displacement, &Widening)| {
        displacement.texels_a_side < widening.widest
    };
    let any_shows_wider = |is_flat: bool| {
        divided
            .iter()
            .flatten()
            .zip(widenings.iter().flatten())
            .any(|both| both.1.is_flat == is_flat && shows_wider(both))
    };
    let only = [true, false]
        .into_iter()
        .find(|is_flat| any_shows_wider(*is_flat));
    for (displacement, widening) in divided.iter_mut().flatten().zip(widenings.iter().flatten()) {
        let is_widened = only.is_none_or(|is_flat| {
            widening.is_flat == is_flat && shows_wider((&*displacement, widening))
        });
        if is_widened {
            let wider = displacement.texels_a_side * WIDENED_BY;
            displacement.texels_a_side = match only {
                Some(_) => wider.min(widening.widest),
                None => wider,
            };
        }
    }
}

/// Whether every corner of `mesh` faces one way.
fn is_flat(mesh: &DrawnMesh) -> bool {
    let Some([x, y, z]) = mesh.normals.first().copied().map(normalized) else {
        return true;
    };
    mesh.normals
        .iter()
        .copied()
        .map(normalized)
        .all(|normal| x * normal[0] + y * normal[1] + z * normal[2] >= FLAT_WITHIN_COSINE)
}

/// The most texels a side of the parts of `mesh` may span and be narrow enough for how far
/// `heights` reach.
fn widest_that_shows(
    displacement: &Displacement,
    mesh: &DrawnMesh,
    heights: &SurfaceHeights,
) -> f32 {
    let (mut across_the_stage, mut across_the_map) = (0.0_f64, 0.0_f64);
    for (positions, coordinates) in mesh
        .positions
        .as_chunks::<3>()
        .0
        .iter()
        .zip(mesh.texture_coordinates.as_chunks::<3>().0)
    {
        let placed = positions.map(|position| mesh.world.transform(position.map(f64::from).into()));
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            let along: Vec3d = placed[b] - placed[a];
            across_the_stage += along.dot(along).sqrt();
            across_the_map += f64::from(displacement.texels_along(coordinates[a], coordinates[b]));
        }
    }
    let widest_part = WIDEST_PART_FOR_ITS_HEIGHTS * f64::from(heights.scale.abs());
    (widest_part * across_the_map / across_the_stage) as f32
}

/// A mesh's corners divided for its height map, as `lay_out_corners` lays them out, three to a
/// triangle.
#[derive(Debug, Default)]
pub(super) struct DividedCorners {
    pub(super) positions: Vec<[f32; 3]>,
    pub(super) normals: Vec<[f32; 3]>,
    pub(super) texture_coordinates: Vec<[f32; 2]>,
    /// Those of the second set its material reads, empty where it reads one.
    pub(super) second_texture_coordinates: Vec<[f32; 2]>,
    pub(super) tangents: Vec<[f32; 4]>,
    /// The way each corner is moved, as `packed_direction` packs it, 0 for one that is not.
    pub(super) moved_along: Vec<u32>,
    /// The normal of the front of the mesh's triangle each triangle is a part of.
    pub(super) fronts: Vec<[f32; 3]>,
}

/// What the triangles at one point of the edges of a mesh say of it.
#[derive(Debug)]
struct AtAnEdge {
    normals: [f32; 3],
    /// Where the first read the height map, in texels of it.
    read_at: [f32; 2],
    /// How the first moves, `None` for one no heights do.
    moved_as: Option<MovedAs>,
    /// Whether another moves otherwise, or reads the map elsewhere.
    torn: bool,
}

/// What corners at one place move alike by: which heights, and how fine a level of them is read.
type MovedAs = (usize, u32);

/// What the triangles at the edges of a mesh, all of its parts together, say of each point of them
/// their heights would move, by `bits_of` the point.
#[derive(Debug, Default)]
pub(super) struct EdgesOfAMesh(HashMap<[u32; 3], AtAnEdge>);

impl EdgesOfAMesh {
    /// Those of the mesh whose `parts` are each divided as its displacement says, `None` for one no
    /// heights move.
    pub(super) fn of(parts: &[(&DrawnMesh, Option<&Displacement>)]) -> Self {
        let mut at_the_edges: HashMap<[u32; 3], AtAnEdge> = HashMap::new();
        // How many parts the first triangle at each edge divides it into, and the points of the
        // edges another divides into another number: their sides meet only where neither is moved.
        let mut parts_of_the_edges: HashMap<[[u32; 3]; 2], usize> = HashMap::new();
        let mut divided_unalike: Vec<[u32; 3]> = Vec::new();
        for (mesh, displacement) in parts {
            let moved_as = displacement.map(|held| (held.moves_like, held.texels_a_side.to_bits()));
            for ((positions, normals), coordinates) in mesh
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .zip(mesh.normals.as_chunks::<3>().0)
                .zip(mesh.texture_coordinates.as_chunks::<3>().0)
            {
                for (edge, parts) in parts_of_each_edge(*displacement, coordinates)
                    .into_iter()
                    .enumerate()
                {
                    let mut ends = [edge, (edge + 1) % 3].map(|corner| bits_of(positions[corner]));
                    ends.sort_unstable();
                    let first = *parts_of_the_edges.entry(ends).or_insert(parts);
                    if first != parts {
                        divided_unalike.extend([first, parts].into_iter().flat_map(|parts| {
                            (0..=parts).map(move |step| {
                                bits_of(on_the_edge(positions, edge, step, parts).0)
                            })
                        }));
                    }
                    for step in 0..parts {
                        let (position, shares) = on_the_edge(positions, edge, step, parts);
                        let normal = normalized(mixed(normals, shares));
                        let read_at = displacement
                            .map_or([0.0; 2], |held| held.texel_at(mixed(coordinates, shares)));
                        at_the_edges
                            .entry(bits_of(position))
                            .and_modify(|held| {
                                held.normals =
                                    std::array::from_fn(|axis| held.normals[axis] + normal[axis]);
                                held.torn |= held.moved_as != moved_as
                                    || displacement
                                        .is_some_and(|by| !by.is_one_place(held.read_at, read_at));
                            })
                            .or_insert(AtAnEdge {
                                normals: normal,
                                read_at,
                                moved_as,
                                torn: false,
                            });
                    }
                }
            }
        }
        for point in divided_unalike {
            if let Some(held) = at_the_edges.get_mut(&point) {
                held.torn = true;
            }
        }
        Self(at_the_edges)
    }

    /// The way the corners at `position` are moved, as `packed_direction` packs it, where the
    /// triangles there are the mesh's.
    fn moved_along(&self, position: [f32; 3]) -> Option<u32> {
        self.0.get(&bits_of(position)).map(|held| {
            if held.torn {
                0
            } else {
                packed_direction(normalized(held.normals))
            }
        })
    }
}

/// The parts of each mesh of `drawn` that has some of its corners moved, by its path, each divided
/// as `displacements` says.
pub(super) fn edges_of_the_moved_meshes<'a>(
    drawn: &[&(&'a DrawnMesh, DrawnGridKind)],
    displacements: &[Option<Displacement>],
) -> HashMap<&'a str, EdgesOfAMesh> {
    let mut parts: HashMap<&str, Vec<(&DrawnMesh, Option<&Displacement>)>> = HashMap::new();
    for (&&(mesh, kind), displacement) in drawn.iter().zip(displacements) {
        if heights_may_move(kind) {
            parts
                .entry(&mesh.path)
                .or_default()
                .push((mesh, displacement.as_ref()));
        }
    }
    parts
        .into_iter()
        .filter(|(_, parts)| parts.iter().any(|(_, displacement)| displacement.is_some()))
        .map(|(path, parts)| (path, EdgesOfAMesh::of(&parts)))
        .collect()
}

/// How many parts each edge of the triangle of `coordinates` is divided into, one where nothing
/// divides it.
fn parts_of_each_edge(
    displacement: Option<&Displacement>,
    coordinates: &[[f32; 2]; 3],
) -> [usize; 3] {
    [(0, 1), (1, 2), (2, 0)]
        .map(|(a, b)| displacement.map_or(1, |held| held.parts(coordinates[a], coordinates[b])))
}

/// A place on a triangle, by the share of each of its three corners.
type Shares = [f32; 3];

/// `mesh` divided as `displacement` says, the corners on `edges` of its mesh moved as they say.
pub(super) fn divided_corners(
    mesh: &DrawnMesh,
    displacement: &Displacement,
    edges: &EdgesOfAMesh,
) -> DividedCorners {
    let mut divided = DividedCorners::default();
    for (triangle, (((positions, normals), coordinates), tangents)) in mesh
        .positions
        .as_chunks::<3>()
        .0
        .iter()
        .zip(mesh.normals.as_chunks::<3>().0)
        .zip(mesh.texture_coordinates.as_chunks::<3>().0)
        .zip(mesh.tangents.as_chunks::<3>().0)
        .enumerate()
    {
        let second = mesh
            .second_texture_coordinates
            .as_ref()
            .and_then(|second| second.as_chunks::<3>().0.get(triangle));
        let edge_parts = parts_of_each_edge(Some(displacement), coordinates);
        let parts = edge_parts.into_iter().max().unwrap_or(1);
        let front = front_of(positions);
        for corner in corners_of_the_parts(parts) {
            let on_edge = edge_of(corner);
            let (position, shares) = match on_edge {
                Some(edge) => {
                    // The nearest of the edge's own points.
                    let along = corner[(edge + 1) % 3];
                    let step = (along * edge_parts[edge] * 2 + parts) / (parts * 2);
                    on_the_edge(positions, edge, step, edge_parts[edge])
                }
                None => {
                    let shares = corner.map(|share| share as f32 / parts as f32);
                    (mixed(positions, shares), shares)
                }
            };
            let normal = normalized(mixed(normals, shares));
            let read_at = mixed(coordinates, shares);
            divided.positions.push(position);
            divided.normals.push(normal);
            divided.texture_coordinates.push(read_at);
            divided
                .second_texture_coordinates
                .extend(second.map(|second| mixed(second, shares)));
            let [x, y, z, _] = mixed(tangents, shares);
            divided.tangents.push([x, y, z, tangents[0][3]]);
            let moved_with_the_edge = on_edge.and_then(|_| edges.moved_along(position));
            divided
                .moved_along
                .push(moved_with_the_edge.unwrap_or_else(|| packed_direction(normal)));
        }
        divided
            .fronts
            .extend(std::iter::repeat_n(front, parts * parts));
    }
    divided
}

/// The normal of the front of the triangle of `positions`, as long as twice its area.
pub(super) fn front_of(positions: &[[f32; 3]; 3]) -> [f32; 3] {
    let [a, b, c] = positions.map(|corner| Vec3d::from(corner.map(f64::from)));
    <[f64; 3]>::from((b - a).cross(c - a)).map(|axis| axis as f32)
}

/// The corners of the `parts * parts` triangles a triangle is divided into, each by how many of the
/// `parts` steps it takes of each of the triangle's corners, wound as the triangle is.
fn corners_of_the_parts(parts: usize) -> impl Iterator<Item = [usize; 3]> {
    let at = move |across: usize, up: usize| [parts - across - up, across, up];
    (0..parts).flat_map(move |up| {
        (0..parts - up).flat_map(move |across| {
            let upright = [at(across, up), at(across + 1, up), at(across, up + 1)];
            let upside_down = (across + up + 2 <= parts).then(|| {
                [
                    at(across + 1, up),
                    at(across + 1, up + 1),
                    at(across, up + 1),
                ]
            });
            upright.into_iter().chain(upside_down.into_iter().flatten())
        })
    })
}

/// The edge `corner` lies on, by the index of the corner it starts from, if it lies on one.
fn edge_of([a, b, c]: [usize; 3]) -> Option<usize> {
    if c == 0 {
        Some(0)
    } else if a == 0 {
        Some(1)
    } else if b == 0 {
        Some(2)
    } else {
        None
    }
}

/// The point `step` of the `parts` parts along `edge` of the triangle of `positions`: found from the
/// same end of the edge by every triangle that has it, so all of them place it alike.
fn on_the_edge(
    positions: &[[f32; 3]; 3],
    edge: usize,
    step: usize,
    parts: usize,
) -> ([f32; 3], Shares) {
    let (from, to) = (edge, (edge + 1) % 3);
    let (from, to, step) = if bits_of(positions[from]) <= bits_of(positions[to]) {
        (from, to, step)
    } else {
        (to, from, parts - step)
    };
    let mut shares = [0.0; 3];
    shares[to] = step as f32 / parts as f32;
    shares[from] = 1.0 - shares[to];
    let position = match step {
        0 => positions[from],
        _ if step == parts => positions[to],
        _ => std::array::from_fn(|axis| {
            positions[from][axis] * shares[from] + positions[to][axis] * shares[to]
        }),
    };
    (position, shares)
}

fn mixed<const N: usize>(corners: &[[f32; N]; 3], shares: Shares) -> [f32; N] {
    std::array::from_fn(|axis| {
        corners[0][axis] * shares[0] + corners[1][axis] * shares[1] + corners[2][axis] * shares[2]
    })
}

fn normalized(vector: [f32; 3]) -> [f32; 3] {
    let length = vector.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
    if length > 0.0 {
        vector.map(|axis| axis / length)
    } else {
        vector
    }
}

/// `position` as what tells it from every other: adding zero makes minus zero zero.
fn bits_of(position: [f32; 3]) -> [u32; 3] {
    position.map(|axis| (axis + 0.0).to_bits())
}

/// `direction`, of unit length, as a whole number from 1 that a float holds exactly, or 0 for no
/// direction: its place on an octahedron unfolded onto a square, 4,096 steps a side.
fn packed_direction(direction: [f32; 3]) -> u32 {
    let reach: f32 = direction.iter().map(|axis| axis.abs()).sum();
    if reach == 0.0 || !reach.is_finite() {
        return 0;
    }
    let [x, y, z] = direction.map(|axis| axis / reach);
    let [x, y] = if z < 0.0 {
        [
            (1.0 - y.abs()) * 1.0_f32.copysign(x),
            (1.0 - x.abs()) * 1.0_f32.copysign(y),
        ]
    } else {
        [x, y]
    };
    let [across, up] = [x, y].map(|at| ((at * 0.5 + 0.5) * DIRECTION_STEPS).round() as u32);
    1 + across + up * 4096
}

#[cfg(test)]
mod tests;
