// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A drawing whose meshes moved, placed from the one before, is the drawing a layout of the moved
//! meshes makes: a see-through mesh's middle moves with it, and the bounds take in where each
//! mesh stands now. An instanced object's mesh is placed only by laying the drawing out again.

use std::collections::HashMap;

use super::glowing_objects::FLOATS_PER_GLOWING_PART;
use super::tests::{a_material, a_triangle};
use super::*;
use crate::scene_drawing::{
    DrawnLight, DrawnLightKind, DrawnMesh, DrawnSkin, INFLUENCES_PER_POINT, MaterialShading,
};

/// A floor, a glass pane drawn see-through, and a dot added as an object drawn as copies, each
/// placed where `worlds` names it, else at the origin.
fn a_floor_a_pane_and_a_dot(worlds: &HashMap<String, Mat4d>) -> SceneDrawing {
    let placed = |mut mesh: DrawnMesh| {
        mesh.world = worlds.get(&mesh.path).copied().unwrap_or(Mat4d::IDENTITY);
        mesh
    };
    SceneDrawing {
        meshes: vec![
            placed(a_triangle("/World/Floor", None)),
            placed(a_triangle("/World/Pane", Some(0))),
            placed(a_triangle("/Added/Dot/Mesh", None)),
        ],
        materials: vec![a_material(MaterialInput::Value(0.5), 0.0)],
        instanced: vec!["/Added/Dot".to_owned()],
        ..SceneDrawing::default()
    }
}

#[test]
fn moved_meshes_are_placed_as_a_layout_of_them_where_they_stand_now() {
    let first = DrawingTextures::of(
        &a_floor_a_pane_and_a_dot(&HashMap::new()),
        EarlierLayout::default(),
    );
    let worlds = HashMap::from([
        (
            "/World/Floor".to_owned(),
            Mat4d::translation([0.0, -1.0, 0.0]),
        ),
        (
            "/World/Pane".to_owned(),
            Mat4d::scale([2.0; 3]) * Mat4d::translation([3.0, 0.0, 4.0]),
        ),
    ]);

    let moved = first
        .with_prims_moved(&worlds)
        .expect("neither is instanced");

    assert_eq!(
        moved,
        DrawingTextures::of(&a_floor_a_pane_and_a_dot(&worlds), first.earlier_layout())
    );
    assert_ne!(moved.see_through[0].middle, first.see_through[0].middle);
}

/// Mental-revert: a see-through mesh bound to a Preview Surface translated to MaterialX keeps the
/// middle it had before the move in its Preview Surface copy, so see-through meshes crossing in
/// depth draw in the order of where they stood.
#[test]
fn a_moved_preview_surface_mesh_drawn_see_through_stands_where_a_layout_puts_it() {
    let with_a_preview_surface = |worlds: &HashMap<String, Mat4d>| {
        let mut drawing = a_floor_a_pane_and_a_dot(worlds);
        drawing.materials[0].shading = MaterialShading::PreviewSurfaceInMaterialX;
        drawing
    };
    let first = DrawingTextures::of(
        &with_a_preview_surface(&HashMap::new()),
        EarlierLayout::default(),
    );
    let the_panes_middle = |drawing: &DrawingTextures| {
        let of_a_material = |each: &&PreviewSurfaceCorners| each.material.is_some();
        let corners = drawing.preview_surface_corners.iter().find(of_a_material);
        corners.expect("the pane's material").corners.see_through[0].middle
    };
    let worlds = HashMap::from([(
        "/World/Pane".to_owned(),
        Mat4d::translation([3.0, 0.0, 4.0]),
    )]);

    let moved = first
        .with_prims_moved(&worlds)
        .expect("the pane moves with its prim");

    assert_eq!(
        moved.preview_surface_corners,
        DrawingTextures::of(&with_a_preview_surface(&worlds), first.earlier_layout())
            .preview_surface_corners
    );
    assert_ne!(the_panes_middle(&moved), the_panes_middle(&first));
}

#[test]
fn an_instanced_objects_mesh_is_placed_only_by_a_layout() {
    let first = DrawingTextures::of(
        &a_floor_a_pane_and_a_dot(&HashMap::new()),
        EarlierLayout::default(),
    );
    let worlds = HashMap::from([(
        "/Added/Dot/Mesh".to_owned(),
        Mat4d::translation([1.0, 0.0, 0.0]),
    )]);

    assert_eq!(first.with_prims_moved(&worlds), None);
}

/// Mental-revert: without the skin's refusal, a skinned mesh would take its prim's world
/// where a drawing of the stage places it at its skeleton's.
#[test]
fn a_skinned_mesh_is_placed_only_by_a_layout() {
    let mut skinned = a_triangle("/World/Body", None);
    skinned.skin = Some(DrawnSkin {
        skeleton: "/World/Skeleton".to_owned(),
        joint_indices: vec![[0; INFLUENCES_PER_POINT]; 3].into(),
        joint_weights: vec![[1.0, 0.0, 0.0, 0.0]; 3].into(),
        joint_transforms: vec![Mat4d::IDENTITY],
    });
    let first = DrawingTextures::of(
        &SceneDrawing {
            meshes: vec![skinned],
            ..SceneDrawing::default()
        },
        EarlierLayout::default(),
    );
    let worlds = HashMap::from([(
        "/World/Body".to_owned(),
        Mat4d::translation([1.0, 0.0, 0.0]),
    )]);

    assert_eq!(first.with_prims_moved(&worlds), None);
}

/// Mental-revert: without the camera's move here, dragging a camera lays the whole drawing out
/// again for each step of the drag.
#[test]
fn a_moved_camera_is_placed_unless_a_face_anchor_stands_where_the_first_sees_the_face() {
    let with_two_cameras = |second: Mat4d, holds_a_face_anchor: bool| SceneDrawing {
        cameras: [("/World/A", Mat4d::IDENTITY), ("/World/B", second)]
            .map(|(path, world)| DrawnCamera {
                path: path.to_owned(),
                world,
                orthographic: false,
                focal_length: 50.0,
                horizontal_aperture: 36.0,
                vertical_aperture: 24.0,
                clipping_range: [0.1, 1000.0],
                f_stop: 0.0,
                focus_distance: 0.0,
            })
            .to_vec(),
        holds_a_face_anchor,
        ..a_floor_a_pane_and_a_dot(&HashMap::new())
    };
    let first = |holds_a_face_anchor| {
        DrawingTextures::of(
            &with_two_cameras(Mat4d::IDENTITY, holds_a_face_anchor),
            EarlierLayout::default(),
        )
    };
    let place = Mat4d::translation([3.0, 0.0, 4.0]);
    let moving = |path: &str| HashMap::from([(path.to_owned(), place)]);

    let plain = first(false);
    let moved = plain.with_prims_moved(&moving("/World/B"));
    assert_eq!(
        moved,
        Some(DrawingTextures::of(
            &with_two_cameras(place, false),
            plain.earlier_layout()
        ))
    );
    assert!(plain.with_prims_moved(&moving("/World/A")).is_some());
    let with_a_face = first(true);
    assert!(with_a_face.with_prims_moved(&moving("/World/B")).is_some());
    assert_eq!(with_a_face.with_prims_moved(&moving("/World/A")), None);
}

#[test]
fn a_mesh_is_shown_in_its_box_where_it_stands_now_and_an_instanced_objects_nowhere() {
    let first = DrawingTextures::of(
        &a_floor_a_pane_and_a_dot(&HashMap::new()),
        EarlierLayout::default(),
    );
    let worlds = HashMap::from([(
        "/World/Floor".to_owned(),
        Mat4d::translation([0.0, -5.0, 0.0]),
    )]);

    let moved = first
        .with_prims_moved(&worlds)
        .expect("it is not instanced");

    let shown = |textures: &DrawingTextures| textures.grids_shown().collect::<Vec<_>>();
    let [floor, dot, pane] = shown(&first)[..] else {
        panic!("three meshes, the see-through one last");
    };
    assert_eq!([floor.0, dot.0, pane.0], [0, 3, 6]);
    assert_eq!(
        [floor.1, dot.1, pane.1],
        [
            ShownWhere::InItsBox,
            ShownWhere::Nowhere,
            ShownWhere::InItsBox
        ]
    );
    assert_eq!(shown(&moved)[0].2[1], floor.2[1] - 5.0);
    assert_eq!(shown(&moved)[2], pane);
}

#[test]
fn a_mesh_its_skin_moves_is_shown_anywhere() {
    let mut drawing = a_floor_a_pane_and_a_dot(&HashMap::new());
    drawing.meshes[0].skin = Some(DrawnSkin {
        skeleton: "/World/Skeleton".to_owned(),
        joint_indices: vec![[0; INFLUENCES_PER_POINT]; 3].into(),
        joint_weights: vec![[1.0, 0.0, 0.0, 0.0]; 3].into(),
        joint_transforms: vec![Mat4d::IDENTITY],
    });

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    let shown = textures.grids_shown().next().map(|(_, shown, _)| shown);
    assert_eq!(shown, Some(ShownWhere::Anywhere));
}

/// Mental-revert: without the look at what each light stands on, a light dragged onto a glowing
/// screen adds its light to the screen's own, and one dragged off leaves the screen lighting
/// nothing. Laid out again for it, a large scene stops for as long as that takes.
#[test]
fn a_moved_light_is_placed_as_it_comes_to_stand_on_a_glow_and_leaves_one() {
    let lit_from = |light: Mat4d, screen: Mat4d| {
        let mut glowing = a_material(MaterialInput::Value(1.0), 0.0);
        glowing.emissive = MaterialInput::Value([2.0; 3]);
        let mut mesh = a_triangle("/World/Screen", Some(0));
        mesh.world = screen;
        SceneDrawing {
            meshes: vec![mesh],
            materials: vec![glowing],
            lights: vec![DrawnLight {
                path: "/World/Light".to_owned(),
                kind: DrawnLightKind::Rect {
                    width: 1.0,
                    height: 1.0,
                },
                // Facing +Z, as the screen does.
                world: Mat4d::rotation_y(std::f64::consts::PI) * light,
                color: [1.0; 3],
                intensity: 3.0,
                cone_angle_degrees: None,
                cone_softness: 0.0,
                casts_shadow: true,
                shadow_softness: 1.0,
                texture: None,
            }],
            ..SceneDrawing::default()
        }
    };
    let laid_out = |drawing: &SceneDrawing| DrawingTextures::of(drawing, EarlierLayout::default());
    let at = |x: f64| Mat4d::translation([x, 0.3, 0.01]);
    let there = Mat4d::translation([5.0, 0.0, 0.0]);
    let moving = |to: &SceneDrawing| {
        HashMap::from([
            ("/World/Light".to_owned(), to.lights[0].world),
            ("/World/Screen".to_owned(), to.meshes[0].world),
        ])
    };
    let placed = |from: &SceneDrawing, to: &SceneDrawing| {
        let placed = laid_out(from).with_prims_moved(&moving(to))?;
        // Each drawing laid out alone numbers its vertices anew.
        let mut again = laid_out(to);
        again.vertices = Arc::clone(&placed.vertices);
        again.deformations = Arc::clone(&placed.deformations);
        assert_eq!(placed, again);
        Some(placed.floats_of_the_glowing_parts().len() / FLOATS_PER_GLOWING_PART)
    };
    let off = lit_from(at(3.0), Mat4d::IDENTITY);
    let on = lit_from(at(0.3), Mat4d::IDENTITY);

    let glow_stood_on = |drawing: &SceneDrawing| {
        let textures = laid_out(drawing);
        let texel = textures.first_light_texel + light_records::TEXEL_OF_THE_IMAGE_OR_GLOW;
        <[f32; 4]>::try_from(&textures.records.texels[texel * 4..][..4]).expect("four floats")
    };
    assert_eq!(glow_stood_on(&off), [0.0; 4]);
    assert_eq!(glow_stood_on(&on), [0.0, 1.5, 0.0, 1.0]);
    let (told, left_to_the_light) = (Some(1), Some(0));
    assert_eq!(placed(&off, &lit_from(at(4.0), Mat4d::IDENTITY)), told);
    assert_eq!(
        placed(&on, &lit_from(at(5.3), there)),
        left_to_the_light,
        "both move together"
    );
    assert_eq!(placed(&off, &on), left_to_the_light);
    assert_eq!(placed(&on, &off), told);
    assert_eq!(
        placed(&on, &lit_from(at(0.3), there)),
        told,
        "the screen moves from under it"
    );
    assert_eq!(
        placed(
            &off,
            &lit_from(Mat4d::scale([2.0; 3]) * at(3.0), Mat4d::IDENTITY)
        ),
        None,
        "its size is what its brightness was worked out from"
    );
}
