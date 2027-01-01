// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;

use openusd::gf::Mat4d;

use super::super::moved_meshes_tests::placed_at;
use super::super::tests::a_material;
use super::*;
use crate::drawing_textures::{DrawingTextures, EarlierLayout, FLOATS_PER_CORNER, TEXELS_PER_MESH};
use crate::scene_drawing::{
    DrawnMaterial, DrawnTexture, MaterialInput, MaterialShading, TextureChannel,
    TextureCoordinatesRead, TextureRead, TextureTexels, TextureWrap,
};

/// `triangles` of corners, each its position and texture coordinates, drawn with material 0, each
/// corner's normal its triangle's own.
fn a_mesh(triangles: &[[([f32; 3], [f32; 2]); 3]]) -> DrawnMesh {
    let corners: Vec<_> = triangles.iter().flatten().collect();
    let normals = triangles.iter().flat_map(|triangle| {
        let normal = normalized(front_of(&triangle.map(|(position, _)| position)));
        [normal; 3]
    });
    DrawnMesh {
        path: "/Wall".to_owned(),
        part: 0,
        world: Mat4d::IDENTITY,
        positions: corners.iter().map(|(position, _)| *position).collect(),
        normals: normals.collect(),
        texture_coordinates: corners.iter().map(|(_, at)| *at).collect(),
        second_texture_coordinates: None,
        tangents: vec![[1.0, 0.0, 0.0, 1.0]; corners.len()].into(),
        material: Some(0),
        display_color: [1.0; 3],
        double_sided: false,
        corner_points: vec![0; corners.len()].into(),
        blend_shapes: None,
        skin: None,
    }
}

/// A square of one unit in the XY plane, its texture spread over it once.
fn a_wall() -> DrawnMesh {
    let at = |x: f32, y: f32| ([x, y, 0.0], [x, y]);
    a_mesh(&[
        [at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0)],
        [at(0.0, 0.0), at(1.0, 1.0), at(0.0, 1.0)],
    ])
}

/// `mesh` drawn with a height map of `size` texels a side, `scale` high.
fn displaced(mesh: DrawnMesh, size: u32, scale: f32) -> SceneDrawing {
    let mut material = a_material(MaterialInput::Value(1.0), 0.0);
    material.shading = MaterialShading::PreviewSurfaceInMaterialX;
    material.displacement = Some(TextureRead {
        texture: 0,
        channel: TextureChannel::G,
        scale: [1.0, scale, 1.0, 1.0],
        bias: [0.0; 4],
        srgb: false,
        wrap: [TextureWrap::Repeat; 2],
        coordinates: TextureCoordinatesRead::default(),
    });
    // Its size alone is read when a mesh is divided.
    let map = DrawnTexture {
        path: "heights.png".to_owned(),
        width: size,
        height: size,
        texels: TextureTexels::Rgba8(Vec::new().into()),
        is_opaque: true,
    };
    SceneDrawing {
        meshes: vec![mesh],
        materials: vec![material],
        textures: vec![map],
        ..SceneDrawing::default()
    }
}

fn divided_as(texels_a_side: f32, size: f32) -> Displacement {
    Displacement {
        texels_a_side,
        texels: [size; 2],
        size: [size; 2],
        moves_like: 0,
    }
}

/// `mesh` divided as `displacement` says, the only part of its mesh.
fn divided_alone(mesh: &DrawnMesh, displacement: &Displacement) -> DividedCorners {
    let edges = EdgesOfAMesh::of(&[(mesh, Some(displacement))]);
    divided_corners(mesh, displacement, &edges)
}

/// How far across the mesh every triangle of `divided` reaches, by the area of all of them.
fn area_of(divided: &DividedCorners) -> f32 {
    let triangles = divided.positions.as_chunks::<3>().0;
    triangles
        .iter()
        .map(|triangle| {
            let [x, y, z] = front_of(triangle);
            (x * x + y * y + z * z).sqrt() / 2.0
        })
        .sum()
}

#[test]
fn a_wall_is_divided_until_its_parts_are_as_fine_as_its_height_map() {
    let textures = DrawingTextures::of(&displaced(a_wall(), 64, 0.05), EarlierLayout::default());

    // The diagonal, 91 texels long, is divided into the most parts, 46 of about two texels.
    assert_eq!(textures.corner_count, 2 * 46 * 46 * 3);
    let level = textures.records.texels[(TEXELS_PER_MESH - 1) * 4];
    assert_eq!(level, 2.0, "read at the level two texels wide, plus one");
    assert!(textures.placed_records[0].heights_reach > 0.049);
    let drawn = textures.bounds.unwrap();
    assert!(drawn.max().z > 0.049 && drawn.min().z < -0.049);
}

#[test]
fn a_mesh_without_heights_or_far_larger_than_them_is_laid_out_as_it_is() {
    let corners = |drawing: &SceneDrawing| {
        DrawingTextures::of(drawing, EarlierLayout::default()).corner_count
    };
    let mut plain = displaced(a_wall(), 64, 0.05);
    plain.materials[0].displacement = None;

    assert_eq!(corners(&plain), 6);
    assert_eq!(corners(&displaced(a_wall(), 64, 0.0)), 6);
    assert_eq!(
        corners(&displaced(a_wall(), 64, 0.0001)),
        6,
        "a part is 300 times as wide"
    );
}

#[test]
fn a_scene_of_large_height_maps_stays_within_what_they_may_add() {
    let textures = DrawingTextures::of(&displaced(a_wall(), 8192, 0.05), EarlierLayout::default());

    let triangles = textures.corner_count / 3;
    assert!(triangles <= MOST_DISPLACED_TRIANGLES, "{triangles}");
    assert!(triangles > MOST_DISPLACED_TRIANGLES / 2, "{triangles}");
}

#[test]
fn a_flat_mesh_gives_up_its_triangles_before_a_curved_one() {
    // Two walls that meet at a fold, beside a flat one.
    let at = |x: f32, y: f32, z: f32, s: f32| ([x, y, z], [s, y]);
    let folded = a_mesh(&[
        [
            at(0.0, 0.0, 0.0, 0.0),
            at(1.0, 0.0, 0.0, 1.0),
            at(1.0, 1.0, 0.0, 1.0),
        ],
        [
            at(1.0, 0.0, 0.0, 1.0),
            at(1.0, 0.0, 1.0, 2.0),
            at(1.0, 1.0, 1.0, 2.0),
        ],
    ]);
    let mut drawing = displaced(a_wall(), 1024, 0.05);
    drawing.meshes.push(folded);
    let drawn: Vec<_> = drawing
        .meshes
        .iter()
        .map(|mesh| (mesh, DrawnGridKind::Mesh))
        .collect();

    let divided = displacements(&drawing, &drawn.iter().collect::<Vec<_>>(), drawn.len());

    let [flat, curved] = [0, 1].map(|index| divided[index].unwrap().texels_a_side);
    assert!(flat > 2.0 * curved, "{flat} beside {curved}");
    let part = flat / 1024.0;
    assert!(part <= 8.0 * 0.05, "a flat one's heights still show");
    let triangles: usize = divided
        .iter()
        .zip(&drawing.meshes)
        .map(|(displacement, mesh)| displacement.unwrap().triangles_of(mesh))
        .sum();
    assert!(triangles <= MOST_DISPLACED_TRIANGLES, "{triangles}");
}

#[test]
fn a_height_map_read_higher_keeps_the_vertices() {
    let mut drawing = displaced(a_wall(), 64, 0.05);
    drawing.geometry_generation = Some(7);
    let first = DrawingTextures::of(&drawing, EarlierLayout::default());
    drawing.materials[0].displacement.as_mut().unwrap().scale = [0.07; 4];

    let second = DrawingTextures::of(&drawing, first.earlier_layout());

    assert_eq!(second.vertices.generation, first.vertices.generation);
    assert_ne!(second.records, first.records);
}

#[test]
fn the_parts_cover_the_triangle_and_wind_as_it_does() {
    // An edge of 3 parts, one of 5 and one of 7.
    let mesh = a_mesh(&[[
        ([0.0, 0.0, 0.0], [0.0, 0.0]),
        ([1.0, 0.0, 0.0], [3.0, 0.0]),
        ([0.0, 1.0, 0.0], [-0.5, 7.0 - 0.02]),
    ]]);
    let divided = divided_alone(&mesh, &divided_as(1.0, 1.0));

    assert!(
        (area_of(&divided) - 0.5).abs() < 1e-5,
        "{}",
        area_of(&divided)
    );
    for triangle in divided.positions.as_chunks::<3>().0 {
        assert!(
            front_of(triangle)[2] >= -1e-7,
            "{triangle:?} is turned over"
        );
    }
    assert_eq!(divided.fronts.len() * 3, divided.positions.len());
}

/// Every way a corner at each place of `divided` is moved.
fn moves_by_place(divided: &DividedCorners) -> HashMap<[u32; 3], Vec<u32>> {
    let mut moves: HashMap<[u32; 3], Vec<u32>> = HashMap::new();
    for (position, moved) in divided.positions.iter().zip(&divided.moved_along) {
        let held = moves.entry(bits_of(*position)).or_default();
        if !held.contains(moved) {
            held.push(*moved);
        }
    }
    moves
}

#[test]
fn a_fold_shared_by_two_walls_is_moved_as_one() {
    // Two walls square to each other along the Y axis, their texture running on over the fold,
    // the second's texture so much wider that its other edges are divided further.
    let fold = [([0.0, 0.0, 0.0], [0.5, 0.0]), ([0.0, 1.0, 0.0], [0.5, 1.0])];
    let mesh = a_mesh(&[
        [fold[0], ([1.0, 0.0, 0.0], [1.0, 0.0]), fold[1]],
        [fold[1], ([0.0, 0.0, 1.0], [-3.0, 0.0]), fold[0]],
    ]);
    let divided = divided_alone(&mesh, &divided_as(1.0, 9.0));
    let moves = moves_by_place(&divided);

    let along_the_fold: Vec<_> = moves
        .iter()
        .filter(|(place, _)| place[0] == 0 && place[2] == 0)
        .collect();
    assert_eq!(
        along_the_fold.len(),
        10,
        "nine parts of it, seen by both walls"
    );
    let between = normalized([normal_x(&mesh, 0) + normal_x(&mesh, 3), 0.0, 1.0]);
    for (_, moved) in along_the_fold {
        assert_eq!(moved.as_slice(), [packed_direction(between)]);
    }
    assert!(moves.values().all(|moved| moved.len() == 1));
}

/// Which way each of two walls that meet at a fold, each with a material of its own, has the
/// corners along the fold moved, with the second's material as `change` leaves it.
fn moves_along_a_fold_between_two_materials(change: impl Fn(&mut DrawnMaterial)) -> [Vec<u32>; 2] {
    let at = |x: f32, y: f32, z: f32, s: f32| ([x, y, z], [s, y]);
    let one = a_mesh(&[[
        at(0.0, 0.0, 0.0, 1.0),
        at(1.0, 0.0, 0.0, 2.0),
        at(0.0, 1.0, 0.0, 1.0),
    ]]);
    let mut other = a_mesh(&[[
        at(0.0, 0.0, 0.0, 1.0),
        at(0.0, 1.0, 0.0, 1.0),
        at(0.0, 0.0, 1.0, 0.0),
    ]]);
    other.part = 1;
    other.material = Some(1);
    let mut drawing = displaced(one, 8, 0.5);
    drawing.meshes.push(other);
    let mut material = drawing.materials[0].clone();
    change(&mut material);
    drawing.materials.push(material);

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    let mut moves = [const { Vec::new() }; 2];
    for corner in textures.vertices.floats.as_chunks::<FLOATS_PER_CORNER>().0 {
        if corner[0] == 0.0 && corner[2] == 0.0 {
            moves[corner[3] as usize].push(corner[THE_POINT] as u32);
        }
    }
    moves
}

/// Where a corner's floats hold its point, or the way it is moved.
const THE_POINT: usize = 13;

#[test]
fn a_fold_between_two_materials_of_the_same_heights_is_moved_as_one() {
    let moves = moves_along_a_fold_between_two_materials(|_| ());

    let between = packed_direction(normalized([1.0, 0.0, 1.0]));
    for part in moves {
        assert!(part.len() > 4 && part.iter().all(|&moved| moved == between));
    }
}

#[test]
fn a_fold_between_two_materials_of_other_heights_stays_where_it_is() {
    let higher = |material: &mut DrawnMaterial| {
        material.displacement.as_mut().unwrap().scale = [0.7; 4];
    };
    let flat = |material: &mut DrawnMaterial| material.displacement = None;

    for [one, other] in [
        moves_along_a_fold_between_two_materials(higher),
        moves_along_a_fold_between_two_materials(flat),
    ] {
        assert!(!one.is_empty() && one.iter().all(|&moved| moved == 0));
        assert!(!other.is_empty() && other.iter().all(|&moved| moved == 0));
    }
}

#[test]
fn a_mesh_with_heights_is_laid_out_again_when_its_size_changes_and_not_when_it_moves() {
    let first = DrawingTextures::of(&displaced(a_wall(), 64, 0.05), EarlierLayout::default());
    let moved_to = |world: Mat4d| {
        let worlds = HashMap::from([("/Wall".to_owned(), world)]);
        first.with_prims_moved(&placed_at(&worlds))
    };

    assert!(moved_to(Mat4d::translation([3.0, 0.0, 4.0])).is_some());
    assert!(moved_to(Mat4d::scale([2.0, 1.0, 1.0])).is_none());
}

#[test]
fn heights_reach_as_far_as_a_map_of_floats_holds() {
    let mut drawing = displaced(a_wall(), 1, 0.02);
    let halves = [0.0, 10.0, 0.0, 1.0, 0.0, -20.0, 0.0, 1.0].map(half::f16::from_f32);
    drawing.textures[0].texels =
        TextureTexels::Rgba16Float(halves.map(half::f16::to_bits).to_vec().into());
    let heights = drawing.materials[0].heights().unwrap();

    assert!((heights.reach(&drawing.textures) - 0.4).abs() < 1e-3);
}

fn normal_x(mesh: &DrawnMesh, corner: usize) -> f32 {
    mesh.normals[corner][0]
}

#[test]
fn a_seam_whose_sides_read_other_parts_of_the_map_stays_where_it_is() {
    let at = |x: f32, y: f32, u: f32| ([x, y, 0.0], [u, y]);
    let seamed = |right: f32| {
        a_mesh(&[
            [at(-1.0, 0.0, 0.0), at(0.0, 0.0, 1.0), at(0.0, 1.0, 1.0)],
            [
                at(0.0, 0.0, right),
                at(1.0, 0.0, right + 1.0),
                at(0.0, 1.0, right),
            ],
        ])
    };
    let moved_on_the_seam = |right: f32| -> Vec<bool> {
        moves_by_place(&divided_alone(&seamed(right), &divided_as(1.0, 4.0)))
            .into_iter()
            .filter(|(place, _)| place[0] == 0)
            .map(|(_, moved)| moved != [0])
            .collect()
    };

    assert_eq!(moved_on_the_seam(0.4), [false; 5]);
    assert_eq!(
        moved_on_the_seam(0.0),
        [true; 5],
        "a whole repeat apart is one place"
    );
    assert_eq!(moved_on_the_seam(0.1), [false; 5], "two fifths of a texel");
}

#[test]
fn a_seam_whose_sides_are_divided_unalike_stays_where_it_is_all_along() {
    let at = |x: f32, y: f32, read_at: [f32; 2]| ([x, y, 0.0], read_at);
    // The right side reads half as much of the map along the edge they share, from the same start.
    let mesh = a_mesh(&[
        [
            at(0.0, 0.0, [0.0, 0.0]),
            at(1.0, 0.0, [1.0, 0.0]),
            at(1.0, 1.0, [1.0, 1.0]),
        ],
        [
            at(1.0, 0.0, [1.0, 0.0]),
            at(2.0, 0.0, [1.5, 0.0]),
            at(1.0, 1.0, [1.0, 0.5]),
        ],
    ]);

    let divided = divided_alone(&mesh, &divided_as(2.0, 8.0));

    let mut on_the_seam = 0;
    for (position, &moved) in divided.positions.iter().zip(&divided.moved_along) {
        if position[0] == 1.0 {
            on_the_seam += 1;
            assert_eq!(moved, 0, "{position:?}");
        }
    }
    assert!(on_the_seam > 0);
    assert!(divided.moved_along.iter().any(|&moved| moved != 0));
}

#[test]
fn a_mesh_laid_out_twice_counts_twice_against_what_heights_may_add() {
    let mut drawing = displaced(a_wall(), 8192, 0.05);
    drawing.meshes[0].double_sided = true;
    drawing.materials[0].opacity = MaterialInput::Value(0.5);

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    let triangles = textures.corner_count / 3;
    assert!(!textures.see_through.is_empty());
    assert!(triangles <= MOST_DISPLACED_TRIANGLES, "{triangles}");
}

#[test]
fn a_direction_is_packed_into_what_a_float_holds_exactly() {
    assert_eq!(packed_direction([0.0; 3]), 0);
    for direction in [
        [0.0, 0.0, -1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [-0.6, 0.0, -0.8],
    ] {
        let packed = packed_direction(direction);
        assert!(packed > 0 && packed as f32 as u32 == packed && packed <= 1 << 24);
    }
    assert_eq!(
        FLOATS_PER_CORNER, 18,
        "a moved corner takes no more than another"
    );
}
