// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::drawing_textures::EarlierLayout;
use crate::drawing_textures::tests::a_drawing;
use crate::scene_drawing::{DrawnCamera, SceneDrawing};

#[test]
fn copies_nearer_and_farther_than_the_scene_are_drawn_whole() {
    let mut drawing = a_drawing();
    let camera = ViewCamera {
        world: Mat4d::translation([2.5, 0.5, 160.0]),
        vertical_field_of_view_degrees: 50.0,
    };
    drawing.cameras = vec![DrawnCamera {
        path: "/World/Camera".to_owned(),
        world: camera.world,
        orthographic: false,
        focal_length: 50.0,
        horizontal_aperture: 36.0,
        vertical_aperture: 24.0,
        clipping_range: [0.1, 10_000.0],
        f_stop: 0.0,
        focus_distance: 0.0,
    }];
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    // Forty in front of the camera and four hundred, the scene a hundred and sixty.
    let copies = Range3d::new([-20.0, -8.0, -240.0].into(), [20.0, 1.0, 120.0].into());
    let views = |copies| {
        [
            drawing_view(&textures, 600, 400, None, None, None, copies),
            editor_drawing_view(&textures, 600, 400, &camera, copies),
        ]
    };
    for view in views(Some(copies)) {
        assert!(view.near <= 40.0 && view.far >= 400.0, "{view:?}");
    }
    for view in views(None) {
        assert!(view.near > 100.0 && view.far < 200.0, "{view:?}");
    }
}

#[test]
fn geometry_behind_the_camera_leaves_its_own_near_plane() {
    let mut drawing = a_drawing();
    drawing.cameras = vec![DrawnCamera {
        path: "/World/Camera".to_owned(),
        world: Mat4d::translation([2.5, 0.5, 0.5]),
        orthographic: false,
        focal_length: 50.0,
        horizontal_aperture: 36.0,
        vertical_aperture: 24.0,
        clipping_range: [0.1, 1000.0],
        f_stop: 0.0,
        focus_distance: 0.0,
    }];
    let mut far_behind = drawing.meshes[0].clone();
    far_behind.world = Mat4d::translation([0.0, 0.0, 50_000.0]);
    drawing.meshes.push(far_behind);
    let view = drawing_view(
        &DrawingTextures::of(&drawing, EarlierLayout::default()),
        600,
        400,
        None,
        None,
        None,
        None,
    );
    assert_eq!(view.near, 0.1);
}

#[test]
fn a_camera_in_a_room_under_a_big_sky_sees_what_stands_a_few_centimeters_ahead() {
    let in_the_room = ViewCamera {
        world: Mat4d::translation([2.5, 0.5, 0.5]),
        vertical_field_of_view_degrees: 50.0,
    };
    let mut drawing = a_drawing();
    drawing.cameras = vec![DrawnCamera {
        path: "/World/Camera".to_owned(),
        world: in_the_room.world,
        orthographic: false,
        focal_length: 50.0,
        horizontal_aperture: 36.0,
        vertical_aperture: 24.0,
        clipping_range: [0.0, 1e30],
        f_stop: 0.0,
        focus_distance: 0.0,
    }];
    let nearest_drawn = |drawing: &SceneDrawing| {
        let textures = DrawingTextures::of(drawing, EarlierLayout::default());
        [
            drawing_view(&textures, 600, 400, None, None, None, None).near,
            editor_drawing_view(&textures, 600, 400, &in_the_room, None).near,
        ]
    };
    for away in [-700_000.0, 700_000.0] {
        let mut sky = drawing.meshes[0].clone();
        sky.world = Mat4d::translation([away, 0.0, away]);
        drawing.meshes.push(sky);
    }

    assert_eq!(nearest_drawn(&drawing), [1.0; 2], "a centimeter");
    drawing.units_per_centimeter = 0.01;
    assert_eq!(
        nearest_drawn(&drawing),
        [0.01; 2],
        "of a stage in meters too"
    );
}
