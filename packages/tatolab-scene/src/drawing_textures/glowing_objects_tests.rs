// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The glowing objects of a drawing are told by how much of their surface faces each way and how
//! bright it is, in parts where they are long, each saying whether it is one of many copies.

use super::glowing_objects::FLOATS_PER_GLOWING_PART;
use super::moved_meshes_tests::placed_at;
use super::tests::{a_material, a_triangle, texel};
use super::*;
use crate::scene_drawing::{DrawnLight, DrawnLightKind, DrawnMaterial};
use std::collections::HashMap;

const LAMP: [f32; 3] = [4.0, 2.0, 1.0];

/// The six faces of a box `sides` long along each axis, its front faces outward.
fn a_box(sides: [f32; 3]) -> Vec<[f32; 3]> {
    let mut corners = Vec::new();
    for axis in 0..3 {
        for side in [-0.5_f32, 0.5] {
            let at = |u: f32, v: f32| {
                let mut corner = [0.0; 3];
                corner[axis] = side * sides[axis];
                corner[(axis + 1) % 3] = u * sides[(axis + 1) % 3];
                corner[(axis + 2) % 3] = v * side.signum() * sides[(axis + 2) % 3];
                corner
            };
            let quad = [at(-0.5, -0.5), at(0.5, -0.5), at(0.5, 0.5), at(-0.5, 0.5)];
            corners.extend([0, 1, 2, 0, 2, 3].map(|corner| quad[corner]));
        }
    }
    corners
}

fn a_lamp(path: &str, corners: Vec<[f32; 3]>, world: Mat4d) -> DrawnMesh {
    DrawnMesh {
        normals: vec![[0.0, 0.0, 1.0]; corners.len()].into(),
        texture_coordinates: vec![[0.0; 2]; corners.len()].into(),
        second_texture_coordinates: None,
        tangents: vec![FLAT_GRID_TANGENT; corners.len()].into(),
        corner_points: (0..corners.len() as u32).collect::<Vec<_>>().into(),
        positions: corners.into(),
        world,
        double_sided: false,
        ..a_triangle(path, Some(0))
    }
}

fn a_scene(meshes: Vec<DrawnMesh>, glow: MaterialInput<[f32; 3]>) -> SceneDrawing {
    SceneDrawing {
        meshes,
        materials: vec![DrawnMaterial {
            emissive: glow,
            ..a_material(MaterialInput::Value(1.0), 0.0)
        }],
        ..SceneDrawing::default()
    }
}

fn parts(textures: &DrawingTextures) -> Vec<[f32; FLOATS_PER_GLOWING_PART]> {
    let floats = textures.floats_of_the_glowing_parts();
    floats.as_chunks::<FLOATS_PER_GLOWING_PART>().0.to_vec()
}

/// The area `part`'s front faces cover seen from the way `v`, as the shaders work it out.
fn covered(part: &[f32; FLOATS_PER_GLOWING_PART], v: [f32; 3]) -> f32 {
    let [x, y, z] = v;
    let [zz, xx, xy, xz, yy, yz] = [part[7], part[8], part[9], part[10], part[11], part[15]];
    let squared =
        xx * x * x + yy * y * y + zz * z * z + 2.0 * (xy * x * y + xz * x * z + yz * y * z);
    let facing = part[4] * x + part[5] * y + part[6] * z;
    f32::midpoint(squared.max(0.0).sqrt(), facing)
}

#[track_caller]
fn assert_near(found: f32, expected: f32, within: f32) {
    assert!(
        (found - expected).abs() <= within,
        "{found} is not {expected} within {within}"
    );
}

#[test]
fn a_panel_shines_from_its_front_by_as_much_of_it_as_faces_the_way() {
    let panel = a_box([2.0, 1.0, 0.0])[30..36].to_vec();
    let world = Mat4d::translation([3.0, 1.0, -2.0]);
    let scene = a_scene(
        vec![a_lamp("/Panel", panel.clone(), world)],
        MaterialInput::Value(LAMP),
    );
    let textures = DrawingTextures::of(&scene, EarlierLayout::default());
    let [part] = parts(&textures)[..] else {
        panic!("a panel twice as long as wide is one part");
    };

    assert_eq!(part[..4], [3.0, 1.0, -2.0, -1.0]);
    assert_eq!(part[12..15], LAMP);
    assert_near(covered(&part, [0.0, 0.0, 1.0]), 2.0, 1e-4);
    assert_near(covered(&part, [0.6, 0.0, 0.8]), 1.6, 1e-4);
    assert_near(covered(&part, [0.0, 0.0, -1.0]), 0.0, 1e-4);
    let height_and_glow = texel(&textures.records, TEXELS_PER_MESH - 1);
    assert_eq!(height_and_glow[1], 1.0, "its record says its glow is told");

    let both_sides = DrawnMesh {
        double_sided: true,
        ..a_lamp("/Panel", panel, world)
    };
    let scene = a_scene(vec![both_sides], MaterialInput::Value(LAMP));
    let textures = DrawingTextures::of(&scene, EarlierLayout::default());
    let part = parts(&textures)[0];
    assert_near(covered(&part, [0.0, 0.0, 1.0]), 2.0, 1e-4);
    assert_near(covered(&part, [0.0, 0.0, -1.0]), 2.0, 1e-4);
}

#[test]
fn a_box_covers_about_what_its_faces_do_every_way_and_follows_its_size() {
    let world = Mat4d::scale([2.0, 2.0, 2.0]);
    let scene = a_scene(
        vec![a_lamp("/Lamp", a_box([0.5; 3]), world)],
        MaterialInput::Value(LAMP),
    );
    let textures = DrawingTextures::of(&scene, EarlierLayout::default());
    let [part] = parts(&textures)[..] else {
        panic!("a box is one part");
    };
    // A box of side 1 covers 1 seen along a side and 1.73 along its diagonal, 1.5 on the whole.
    assert_near(covered(&part, [1.0, 0.0, 0.0]), 1.732, 1e-3);
    let along = 1.0 / 3.0_f32.sqrt();
    assert_near(covered(&part, [along, along, along]), 1.732, 1e-3);

    let moved = HashMap::from([(
        "/Lamp".to_owned(),
        world * Mat4d::translation([5.0, 0.0, 0.0]),
    )]);
    let moved = textures
        .with_prims_moved(&placed_at(&moved))
        .expect("it moves alone");
    assert_eq!(parts(&moved)[0][..3], [5.0, 0.0, 0.0]);
}

#[test]
fn a_long_tube_is_told_in_parts_that_add_up_to_it() {
    // Boxes end to end, as a tube cut into rings is.
    let tube: Vec<[f32; 3]> = (0..32)
        .flat_map(|ring| {
            a_box([0.1; 3])
                .into_iter()
                .map(move |[x, y, z]| [x + 0.1 * ring as f32, y, z])
        })
        .collect();
    let scene = a_scene(
        vec![a_lamp("/Tube", tube, Mat4d::IDENTITY)],
        MaterialInput::Value(LAMP),
    );
    let told = parts(&DrawingTextures::of(&scene, EarlierLayout::default()));

    assert_eq!(told.len(), 8);
    assert!(told.windows(2).all(|two| two[0][0] < two[1][0]));
}

#[test]
fn a_copied_object_names_itself_and_what_does_not_glow_by_itself_is_left_out() {
    let lamp = |path: &str| a_lamp(path, a_box([0.5; 3]), Mat4d::IDENTITY);
    let copied = SceneDrawing {
        instanced: vec!["/Floor".to_owned(), "/Lamp".to_owned()],
        ..a_scene(vec![lamp("/Lamp")], MaterialInput::Value(LAMP))
    };
    assert_eq!(
        parts(&DrawingTextures::of(&copied, EarlierLayout::default()))[0][3],
        1.0
    );

    let dark = a_scene(vec![lamp("/Lamp")], MaterialInput::Value([0.0; 3]));
    let textures = DrawingTextures::of(&dark, EarlierLayout::default());
    assert!(parts(&textures).is_empty());
    assert_eq!(texel(&textures.records, TEXELS_PER_MESH - 1)[1], 0.0);

    let mut unseen = a_scene(vec![lamp("/Lamp")], MaterialInput::Value(LAMP));
    unseen.materials[0].opacity = MaterialInput::Value(0.0);
    unseen.materials[0].opacity_threshold = 0.5;
    assert!(parts(&DrawingTextures::of(&unseen, EarlierLayout::default())).is_empty());

    let front = Mat4d::rotation_y(std::f64::consts::PI) * Mat4d::translation([0.0, 0.0, 0.26]);
    let lit_for = SceneDrawing {
        lights: vec![DrawnLight {
            kind: DrawnLightKind::Rect {
                width: 0.5,
                height: 0.5,
            },
            world: front,
            path: "/Light".to_owned(),
            color: [1.0; 3],
            intensity: 3.0,
            cone_angle_degrees: None,
            cone_softness: 0.0,
            casts_shadow: true,
            shadow_softness: 1.0,
            mirrored: 1.0,
            texture: None,
        }],
        ..a_scene(vec![lamp("/Lamp")], MaterialInput::Value(LAMP))
    };
    assert!(parts(&DrawingTextures::of(&lit_for, EarlierLayout::default())).is_empty());
}
