// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mesh of many triangles is laid out again in fewer, each step no farther off it than it says.

use super::tests::{a_drawing, a_triangle};
use super::{DrawingTextures, EarlierLayout, FACES_OFFSET, FLOATS_PER_CORNER};
use crate::scene_drawing::{
    DrawnMesh, DrawnSkin, INFLUENCES_PER_POINT, MaterialInput, SceneDrawing,
};

/// A ball of radius 1, `around` by half as many faces of two triangles.
fn a_ball(path: &str, around: usize, double_sided: bool) -> DrawnMesh {
    let down = around / 2;
    let at = |across: usize, along: usize| -> ([f32; 3], [f32; 2]) {
        let (turned, sunk) = (
            std::f32::consts::TAU * (across % around) as f32 / around as f32,
            std::f32::consts::PI * along as f32 / down as f32,
        );
        (
            [
                sunk.sin() * turned.cos(),
                sunk.cos(),
                -sunk.sin() * turned.sin(),
            ],
            [across as f32 / around as f32, along as f32 / down as f32],
        )
    };
    let corners: Vec<_> = (0..down)
        .flat_map(|along| (0..around).map(move |across| (across, along)))
        .flat_map(|(x, y)| {
            [
                (x, y),
                (x, y + 1),
                (x + 1, y + 1),
                (x, y),
                (x + 1, y + 1),
                (x + 1, y),
            ]
        })
        .map(|(across, along)| at(across, along))
        .collect();
    DrawnMesh {
        positions: corners.iter().map(|corner| corner.0).collect(),
        normals: corners.iter().map(|corner| corner.0).collect(),
        texture_coordinates: corners.iter().map(|corner| corner.1).collect(),
        tangents: vec![[1.0, 0.0, 0.0, 1.0]; corners.len()].into(),
        // A point for each corner, as a file may hold them: what matters is that they hold the same.
        corner_points: (0..corners.len() as u32).collect(),
        double_sided,
        ..a_triangle(path, None)
    }
}

fn of(meshes: Vec<DrawnMesh>) -> DrawingTextures {
    let drawing = SceneDrawing {
        meshes,
        ..SceneDrawing::default()
    };
    DrawingTextures::of(&drawing, EarlierLayout::default())
}

fn floats_at(textures: &DrawingTextures, vertex: u32, first: usize) -> [f32; 3] {
    let at = vertex as usize * FLOATS_PER_CORNER + first;
    textures.vertices.floats[at..at + 3].try_into().unwrap()
}

/// Whether two of these corners lie at one end of the ball.
fn at_an_end(corners: [[f32; 3]; 3]) -> bool {
    corners.iter().filter(|at| at[1].abs() > 0.99999).count() > 1
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

#[test]
fn a_ball_is_laid_out_in_fewer_and_fewer_triangles_each_near_it_and_facing_out() {
    for double_sided in [false, true] {
        let textures = of(vec![
            a_triangle("/Small", None),
            a_ball("/Ball", 64, double_sided),
        ]);
        let simpler = &textures.vertices.simpler;
        assert!(simpler.meshes.len() >= 3, "{}", simpler.meshes.len());
        let (mut triangles_before, mut off_before) = (64 * 64, 0.0);
        for mesh in &simpler.meshes {
            assert_eq!(mesh.first_corner, 3, "only the ball is worth it");
            let corners = &simpler.vertices[mesh.corners.clone()];
            let triangles = corners.len() / 3;
            assert!(triangles * 10 <= triangles_before * 8, "{triangles}");
            assert!(mesh.off >= off_before);
            (triangles_before, off_before) = (triangles, mesh.off);
            for triangle in corners.as_chunks::<3>().0 {
                let middle = triangle
                    .map(|vertex| floats_at(&textures, vertex, 0))
                    .iter()
                    .fold([0.0; 3], |sum, at| [0, 1, 2].map(|i| sum[i] + at[i] / 3.0));
                let length = dot(middle, middle).sqrt();
                // The box of the ball has a half diagonal of the root of 3.
                assert!(1.0 - length <= 1.7 * mesh.off * 3.0_f32.sqrt(), "{length}");
                // The triangles at its ends, two corners in one place, face no way.
                if !double_sided
                    && !at_an_end(triangle.map(|vertex| floats_at(&textures, vertex, 0)))
                {
                    let front = floats_at(&textures, triangle[0], FACES_OFFSET - 3);
                    let as_it_faces = dot(front, middle) / (dot(front, front).sqrt() * length);
                    assert!(as_it_faces > 0.8, "{front:?} {middle:?}");
                }
            }
        }
    }
}

#[test]
fn what_is_moved_apart_only_when_drawn_keeps_every_triangle() {
    let second = DrawnMesh {
        second_texture_coordinates: Some(vec![[0.0; 2]; 6 * 64 * 32].into()),
        ..a_ball("/Lightmapped", 64, false)
    };

    assert!(of(vec![second]).vertices.simpler.meshes.is_empty());
}

#[test]
fn a_drawing_that_keeps_its_corners_keeps_its_simpler_meshes() {
    let drawing = SceneDrawing {
        meshes: vec![a_ball("/Ball", 32, false)],
        ..SceneDrawing::default()
    };
    let first = DrawingTextures::of(&drawing, EarlierLayout::default());

    let again = DrawingTextures::of(&drawing, first.earlier_layout());

    assert_eq!(again.vertices.generation, first.vertices.generation);
    assert!(!again.vertices.simpler.meshes.is_empty());
    assert_eq!(again.vertices.simpler, first.vertices.simpler);
}

#[test]
fn a_mesh_that_turns_see_through_loses_its_simpler_meshes() {
    let mut drawing = SceneDrawing {
        meshes: vec![DrawnMesh {
            material: Some(0),
            ..a_ball("/Ball", 32, false)
        }],
        ..a_drawing()
    };
    drawing.materials[0].opacity_threshold = 0.0;
    let solid = DrawingTextures::of(&drawing, EarlierLayout::default());
    drawing.materials[0].opacity = MaterialInput::Value(0.5);

    let see_through = DrawingTextures::of(&drawing, solid.earlier_layout());

    assert!(!solid.vertices.simpler.meshes.is_empty());
    assert!(see_through.vertices.simpler.meshes.is_empty());
    assert_ne!(see_through.vertices.generation, solid.vertices.generation);
}

#[test]
fn a_point_another_joint_moves_stays_in_every_simpler_mesh() {
    let mut ball = a_ball("/Ball", 64, false);
    // One point in the middle of a side, which alone is its joint's.
    let moved = ball.positions[6 * (16 * 64 + 7)];
    let is_it = |at: &[f32; 3]| (0..3).all(|axis| (at[axis] - moved[axis]).abs() < 1e-5);
    ball.corner_points = (ball.positions.iter())
        .map(|at| u32::from(is_it(at)))
        .collect();
    let skin = DrawnSkin {
        skeleton: "/Skeleton".to_owned(),
        joint_indices: [0, 1].map(|joint| [joint; INFLUENCES_PER_POINT]).into(),
        joint_weights: [[1.0, 0.0, 0.0, 0.0]; 2].into(),
        joint_transforms: vec![openusd::gf::Mat4d::IDENTITY; 2],
    };
    let holds_it = |mesh: DrawnMesh| {
        let textures = of(vec![mesh]);
        let simpler = &textures.vertices.simpler;
        let mut of_each = simpler.meshes.iter().map(|mesh| {
            let vertices = &simpler.vertices[mesh.corners.clone()];
            vertices
                .iter()
                .any(|&vertex| is_it(&floats_at(&textures, vertex, 0)))
        });
        (simpler.meshes.len() > 1, of_each.all(|holds| holds))
    };

    assert_eq!(holds_it(ball.clone()), (true, false));
    assert_eq!(
        holds_it(DrawnMesh {
            skin: Some(skin),
            ..ball
        }),
        (true, true)
    );
}
