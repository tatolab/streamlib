// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::scene_drawing::{
    DrawnCamera, DrawnLight, DrawnLightKind, DrawnMaterial, DrawnMesh, DrawnTexture,
};
use openusd::gf::Vec3d;

fn texel(texture: &FloatTexture, index: usize) -> [f32; 4] {
    std::array::from_fn(|component| texture.texels[index * 4 + component])
}

fn a_read_of(texture: usize, channel: TextureChannel) -> TextureRead {
    TextureRead {
        texture,
        channel,
        scale: [1.0, 0.5, 0.25, 1.0],
        bias: [0.0, 0.0, -1.0, 0.0],
        srgb: true,
        wrap: [TextureWrap::Clamp, TextureWrap::Mirror],
    }
}

/// One triangle moved 2 along X, its base colour read from the second of two textures, under a
/// distant light turned to face down.
fn a_drawing() -> SceneDrawing {
    SceneDrawing {
        meshes: vec![DrawnMesh {
            path: "/World/Shard".to_owned(),
            world: Mat4d::translation([2.0, 0.0, 0.0]),
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            texture_coordinates: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            material: Some(0),
            display_color: [0.5, 0.5, 0.5],
            double_sided: true,
        }],
        materials: vec![DrawnMaterial {
            path: "/World/Looks/Shard".to_owned(),
            base_color: MaterialInput::Texture(a_read_of(1, TextureChannel::Rgb)),
            opacity: MaterialInput::Value(1.0),
            opacity_threshold: 0.5,
            metallic: MaterialInput::Value(0.25),
            roughness: MaterialInput::Value(0.75),
            emissive: MaterialInput::Value([0.0, 0.1, 0.0]),
            normal: None,
            occlusion: Some(a_read_of(0, TextureChannel::R)),
            texture_coordinates_primvar: "st".to_owned(),
        }],
        textures: vec![
            DrawnTexture {
                path: "a.png".to_owned(),
                width: 4,
                height: 2,
                rgba: vec![10; 4 * 2 * 4].into(),
            },
            DrawnTexture {
                path: "b.png".to_owned(),
                width: 2,
                height: 4,
                rgba: vec![200; 2 * 4 * 4].into(),
            },
        ],
        lights: vec![DrawnLight {
            path: "/World/Sun".to_owned(),
            kind: DrawnLightKind::Distant,
            world: Mat4d::rotation_x(-std::f64::consts::FRAC_PI_2),
            color: [1.0, 0.5, 0.25],
            intensity: 3.0,
            cone_angle_degrees: None,
        }],
        ..SceneDrawing::default()
    }
}

#[test]
fn each_corner_takes_three_texels_and_names_its_mesh() {
    let textures = DrawingTextures::of(&a_drawing(), None);
    assert_eq!(textures.corner_count, 3);
    assert_eq!(textures.corners.rows, 1);
    assert_eq!(textures.corners.texels.len(), DATA_TEXTURE_WIDTH * 4);
    assert_eq!(texel(&textures.corners, 3), [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(texel(&textures.corners, 4), [0.0, 0.0, 1.0, 0.0]);
    assert_eq!(texel(&textures.corners, 8), [0.0, 1.0, 0.0, 0.0]);
    let bounds = textures.bounds.unwrap();
    assert_eq!(bounds.min(), [2.0, 0.0, 0.0].into());
    assert_eq!(bounds.max(), [3.0, 1.0, 0.0].into());
}

#[test]
fn a_mesh_record_holds_its_transforms_its_material_and_its_colour() {
    let textures = DrawingTextures::of(&a_drawing(), None);
    assert_eq!(texel(&textures.records, 3), [2.0, 0.0, 0.0, 1.0]);
    assert_eq!(texel(&textures.records, 4), [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(texel(&textures.records, 7), [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(texel(&textures.records, 8), [0.5, 0.5, 0.5, 0.0]);
    assert_eq!(textures.first_material_texel, TEXELS_PER_MESH);
}

#[test]
fn a_material_record_holds_each_input_as_a_value_or_a_texture_read() {
    let textures = DrawingTextures::of(&a_drawing(), None);
    let first = textures.first_material_texel;
    let input = |index: usize, offset: usize| {
        texel(
            &textures.records,
            first + 1 + index * TEXELS_PER_MATERIAL_INPUT + offset,
        )
    };
    assert_eq!(texel(&textures.records, first), [0.5, 0.0, 0.0, 0.0]);
    // The base colour is read from the second texture, sRGB, clamped across and mirrored down.
    assert_eq!(input(0, 0)[3], 1.0);
    let rectangle = input(0, 1);
    assert!(rectangle[2] > 0.0 && rectangle[3] > 0.0, "{rectangle:?}");
    assert_eq!(input(0, 2), [1.0, 0.5, 0.25, 1.0]);
    assert_eq!(input(0, 3), [0.0, 0.0, -1.0, 0.0]);
    assert_eq!(input(0, 4), [0.0, 1.0, 1.0, 2.0]);
    assert_eq!(input(2, 0), [0.25, 0.25, 0.25, 0.0]);
    assert_eq!(input(3, 0), [0.75, 0.75, 0.75, 0.0]);
    assert_eq!(input(4, 0), [0.0, 0.1, 0.0, 0.0]);
    // No normal map: a flat normal; the occlusion map reads the red channel of the first.
    assert_eq!(input(5, 0), [0.0, 0.0, 1.0, 0.0]);
    assert_eq!(input(6, 0)[3], 1.0);
    assert_eq!(input(6, 4)[0], 1.0);
    assert_eq!(
        textures.first_light_texel,
        first + TEXELS_PER_MATERIAL,
        "the lights follow the one material"
    );
}

#[test]
fn a_light_record_says_where_the_light_faces() {
    let textures = DrawingTextures::of(&a_drawing(), None);
    let first = textures.first_light_texel;
    assert_eq!(textures.light_count, 1);
    assert_eq!(texel(&textures.records, first), [0.0, 3.0, -2.0, 0.0]);
    assert_eq!(texel(&textures.records, first + 1), [1.0, 0.5, 0.25, 0.0]);
    let facing = texel(&textures.records, first + 3);
    // Turned a quarter about X, its -Z faces down.
    assert!((facing[1] + 1.0).abs() < 1e-6, "{facing:?}");
}

#[test]
fn the_atlas_holds_every_texture_apart_and_reads_inside_each() {
    let textures = DrawingTextures::of(&a_drawing(), None);
    let (width, height) = (textures.atlas.width, textures.atlas.height);
    assert_eq!(textures.atlas.rgba.len(), (width * height * 4) as usize);
    let rectangles = atlas::packed(&a_drawing().textures).rectangles;
    let pixel_box = |[left, top, wide, tall]: [f32; 4]| {
        let x = (left * width as f32 - 0.5).round() as u32;
        let y = (top * height as f32 - 0.5).round() as u32;
        let w = (wide * width as f32 + 1.0).round() as u32;
        let h = (tall * height as f32 + 1.0).round() as u32;
        (x, y, w, h)
    };
    let (_, _, w, h) = pixel_box(rectangles[0]);
    assert_eq!((w, h), (4, 2));
    let (x, y, w, h) = pixel_box(rectangles[1]);
    assert_eq!((w, h), (2, 4));
    for row in y..y + h {
        for column in x..x + w {
            let at = ((row * width + column) * 4) as usize;
            assert_eq!(textures.atlas.rgba[at], 200, "({column}, {row})");
        }
    }
    let (x, y, w, h) = pixel_box(rectangles[0]);
    for row in y..y + h {
        for column in x..x + w {
            assert_eq!(
                textures.atlas.rgba[((row * width + column) * 4) as usize],
                10
            );
        }
    }
}

#[test]
fn a_drawing_of_the_same_textures_keeps_the_earlier_atlas_and_one_of_others_packs_anew() {
    let first = DrawingTextures::of(&a_drawing(), None);
    let again = DrawingTextures::of(&a_drawing(), Some(Arc::clone(&first.atlas)));
    assert!(Arc::ptr_eq(&first.atlas, &again.atlas));
    let mut other = a_drawing();
    other.textures.pop();
    let repacked = DrawingTextures::of(&other, Some(Arc::clone(&first.atlas)));
    assert_ne!(repacked.atlas.generation, first.atlas.generation);
}

#[test]
fn a_texture_too_large_for_the_atlas_is_shrunk() {
    let large = DrawnTexture {
        path: "large.png".to_owned(),
        width: 4096,
        height: 16,
        rgba: vec![7; 4096 * 16 * 4].into(),
    };
    let packed = atlas::packed(std::slice::from_ref(&large));
    assert_eq!((packed.width, packed.height), (2048, 8));
}

/// Where `point` lands in normalized device coordinates under `view`.
fn device_coordinates(view: &DrawingView, point: [f32; 3]) -> [f32; 3] {
    let [x, y, z] = point;
    let clip: [f32; 4] = std::array::from_fn(|column| {
        let [a, b, c, d] = view.clip_columns[column];
        x * a + y * b + z * c + d
    });
    [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]]
}

#[test]
fn a_scene_without_a_camera_is_framed_whole_from_its_front() {
    let textures = DrawingTextures::of(&a_drawing(), None);
    let view = drawing_view(&textures, 1280, 720, None);
    let centre = device_coordinates(&view, [2.5, 0.5, 0.0]);
    assert!(
        centre[0].abs() < 1e-4 && centre[1].abs() < 1e-4,
        "{centre:?}"
    );
    assert!(
        view.eye[2] > 0.0,
        "the camera stands in front, along +Z: {view:?}"
    );
    for corner in textures.bounds.unwrap().corners() {
        let landed = device_coordinates(&view, [corner.x as f32, corner.y as f32, corner.z as f32]);
        assert!(landed[0].abs() < 1.0 && landed[1].abs() < 1.0, "{landed:?}");
        assert!((0.0..=1.0).contains(&landed[2]), "{landed:?}");
    }
}

#[test]
fn a_framing_kept_from_an_earlier_drawing_shows_a_moved_scene_moved() {
    let textures = DrawingTextures::of(&a_drawing(), None);
    let first = textures.bounds.unwrap();
    let one = Vec3d::from([1.0; 3]);
    let moved = Range3d::new(first.min() + one, first.max() + one);
    let kept = drawing_view(&textures, 1280, 720, Some(first));
    let reframed = drawing_view(&textures, 1280, 720, Some(moved));
    assert_eq!(kept, drawing_view(&textures, 1280, 720, None));
    for axis in 0..3 {
        assert!(
            (reframed.eye[axis] - kept.eye[axis] - 1.0).abs() < 1e-4,
            "{reframed:?} {kept:?}"
        );
    }
    assert_eq!(
        reframed.forward, kept.forward,
        "the framing camera moves without turning"
    );
}

#[test]
fn a_stage_camera_is_looked_through_with_up_on_top() {
    let mut drawing = a_drawing();
    drawing.camera = Some(DrawnCamera {
        path: "/World/Camera".to_owned(),
        world: Mat4d::translation([2.5, 0.5, 10.0]),
        orthographic: false,
        focal_length: 50.0,
        horizontal_aperture: 36.0,
        vertical_aperture: 24.0,
        clipping_range: [0.1, 1000.0],
    });
    let textures = DrawingTextures::of(&drawing, None);
    let view = drawing_view(&textures, 600, 400, None);
    assert_eq!(view.forward, [0.0, 0.0, -1.0]);
    let ahead = device_coordinates(&view, [2.5, 0.5, 0.0]);
    assert!(ahead[0].abs() < 1e-5 && ahead[1].abs() < 1e-5, "{ahead:?}");
    // Vulkan's y points down, so a point above the centre lands at a negative y.
    assert!(device_coordinates(&view, [2.5, 1.0, 0.0])[1] < 0.0);
    // The depths drawn hug the scene: its one depth sits well inside them.
    assert!(view.near > 9.0 && view.far < 11.0, "{view:?}");
}

#[test]
fn a_drawing_with_more_rows_than_fit_is_refused_saying_how_many_triangles_fit() {
    let drawing = a_drawing();
    assert!(DrawingTextures::check_it_fits(&drawing, 1).is_ok());
    let refused = DrawingTextures::check_it_fits(&drawing, 0).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "the scene has 1 triangles, more than the 0 the Scene Render draws"
    );
}

#[test]
fn a_mesh_under_a_mirroring_transform_says_its_front_winds_clockwise() {
    let mut drawing = a_drawing();
    assert_eq!(
        texel(&DrawingTextures::of(&drawing, None).records, 7)[2],
        0.0
    );
    drawing.meshes[0].world = Mat4d::scale([-1.0, 1.0, 1.0]);
    assert_eq!(
        texel(&DrawingTextures::of(&drawing, None).records, 7)[2],
        1.0
    );
}

/// `a_drawing` seen through an orthographic camera at `(2.5, 0.5, 10)` whose frame is
/// `width` by `height` scene units, clipping between `clipping`.
fn through_an_orthographic_camera(width: f32, height: f32, clipping: [f32; 2]) -> DrawingTextures {
    let mut drawing = a_drawing();
    drawing.camera = Some(DrawnCamera {
        path: "/World/Camera".to_owned(),
        world: Mat4d::translation([2.5, 0.5, 10.0]),
        orthographic: true,
        focal_length: 50.0,
        horizontal_aperture: width * 10.0,
        vertical_aperture: height * 10.0,
        clipping_range: clipping,
    });
    DrawingTextures::of(&drawing, None)
}

#[test]
fn a_camera_frame_wider_than_the_picture_is_fitted_across_it() {
    // Four units across and two down, in a square picture: the width fits, as a viewer fits it.
    let textures = through_an_orthographic_camera(4.0, 2.0, [0.1, 100.0]);
    let view = drawing_view(&textures, 400, 400, None);
    let edge = device_coordinates(&view, [2.5 + 2.0, 0.5, 0.0]);
    assert!((edge[0] - 1.0).abs() < 1e-5, "{edge:?}");
    let top = device_coordinates(&view, [2.5, 0.5 + 2.0, 0.0]);
    assert!((top[1] + 1.0).abs() < 1e-5, "{top:?}");
}

#[test]
fn a_scene_outside_the_camera_clip_range_stays_clipped() {
    // The scene sits ten units ahead; the camera draws from one to five.
    let textures = through_an_orthographic_camera(4.0, 4.0, [1.0, 5.0]);
    let view = drawing_view(&textures, 400, 400, None);
    assert_eq!((view.near, view.far), (1.0, 5.0));
    assert!(
        device_coordinates(&view, [2.5, 0.5, 0.0])[2] > 1.0,
        "{view:?}"
    );
}

#[test]
fn geometry_behind_the_camera_leaves_its_own_near_plane() {
    let mut drawing = a_drawing();
    drawing.camera = Some(DrawnCamera {
        path: "/World/Camera".to_owned(),
        world: Mat4d::translation([2.5, 0.5, 0.5]),
        orthographic: false,
        focal_length: 50.0,
        horizontal_aperture: 36.0,
        vertical_aperture: 24.0,
        clipping_range: [0.1, 1000.0],
    });
    let mut far_behind = drawing.meshes[0].clone();
    far_behind.world = Mat4d::translation([0.0, 0.0, 50_000.0]);
    drawing.meshes.push(far_behind);
    let view = drawing_view(&DrawingTextures::of(&drawing, None), 600, 400, None);
    assert_eq!(view.near, 0.1);
}

/// The distance ahead of the camera the vertex shader hands the depth pass for `point`: clip
/// w for a perspective view, and near plus clip z across the clip range for an orthographic
/// one.
fn camera_depth_the_shader_reads(view: &DrawingView, point: [f32; 3]) -> f32 {
    let [x, y, z] = point;
    let clip: [f32; 4] = std::array::from_fn(|column| {
        let [a, b, c, d] = view.clip_columns[column];
        x * a + y * b + z * c + d
    });
    if view.orthographic {
        view.near + clip[2] * (view.far - view.near)
    } else {
        clip[3]
    }
}

#[test]
fn the_depth_the_shader_reads_is_the_distance_ahead_of_either_camera() {
    // Both cameras sit at z 10 looking down -Z, so a point at z 7 is three units ahead.
    let orthographic = through_an_orthographic_camera(4.0, 4.0, [1.0, 20.0]);
    let mut perspective = orthographic.clone();
    if let Some(camera) = perspective.camera.as_mut() {
        camera.orthographic = false;
    }
    for textures in [orthographic, perspective] {
        let view = drawing_view(&textures, 400, 400, None);
        let ahead = camera_depth_the_shader_reads(&view, [2.5, 0.5, 7.0]);
        assert!((ahead - 3.0).abs() < 1e-4, "{ahead} for {view:?}");
    }
}

/// A view camera at `eye` looking at `target` with +Y up, as an editor orbits one.
fn a_view_camera_at(eye: [f64; 3], target: [f64; 3]) -> ViewCamera {
    ViewCamera {
        world: drawing_view::looking_at(eye.into(), target.into(), [0.0, 1.0, 0.0].into()),
        vertical_field_of_view_degrees: 40.0,
    }
}

/// The pixel of a picture `width` by `height` that `point` is drawn at under `view`.
fn pixel_of(view: &DrawingView, point: [f32; 3], width: u32, height: u32) -> [f64; 2] {
    let [x, y, _] = device_coordinates(view, point);
    [
        (f64::from(x) + 1.0) / 2.0 * f64::from(width),
        (f64::from(y) + 1.0) / 2.0 * f64::from(height),
    ]
}

#[test]
fn an_editor_view_looks_through_its_view_camera_and_leaves_the_stage_camera_as_it_was() {
    let mut drawing = a_drawing();
    drawing.camera = Some(DrawnCamera {
        path: "/World/Camera".to_owned(),
        world: Mat4d::translation([2.5, 0.5, 10.0]),
        orthographic: false,
        focal_length: 50.0,
        horizontal_aperture: 36.0,
        vertical_aperture: 24.0,
        clipping_range: [0.1, 1000.0],
    });
    let textures = DrawingTextures::of(&drawing, None);
    let stage_view = drawing_view(&textures, 600, 400, None);
    let camera = a_view_camera_at([8.0, 0.5, 0.0], [2.5, 0.5, 0.0]);
    let editor_view = editor_drawing_view(&textures, 600, 400, &camera);

    assert_eq!(editor_view.forward, [-1.0, 0.0, 0.0]);
    let centre = device_coordinates(&editor_view, [2.5, 0.5, 0.0]);
    assert!(
        centre[0].abs() < 1e-5 && centre[1].abs() < 1e-5,
        "{centre:?}"
    );
    assert!((0.0..=1.0).contains(&centre[2]), "{centre:?}");
    // A vertical field of 40 degrees: a point at its top edge, 20 degrees up, lands at y = -1.
    let rise = 5.5 * 20f64.to_radians().tan();
    let top = device_coordinates(&editor_view, [2.5, 0.5 + rise as f32, 0.0]);
    assert!((top[1] + 1.0).abs() < 1e-4, "{top:?}");
    assert_eq!(drawing_view(&textures, 600, 400, None), stage_view);
    assert_eq!(stage_view.forward, [0.0, 0.0, -1.0]);
}

#[test]
fn the_view_and_projection_multiply_to_the_matrix_the_shader_reads() {
    let textures = DrawingTextures::of(&a_drawing(), None);
    let camera = a_view_camera_at([4.0, 3.0, 6.0], [2.0, 0.0, 0.0]);
    let view = editor_drawing_view(&textures, 640, 360, &camera);
    let product = view.view * view.projection;
    for (column, numbers) in view.clip_columns.iter().enumerate() {
        for (row, number) in numbers.iter().enumerate() {
            assert!((f64::from(*number) - product[(row, column)]).abs() < 1e-5);
        }
    }
}

#[test]
fn a_point_on_a_mesh_picks_its_prim_and_empty_space_picks_none() {
    let textures = DrawingTextures::of(&a_drawing(), None);
    let camera = a_view_camera_at([2.3, 0.3, 5.0], [2.3, 0.3, 0.0]);
    let view = editor_drawing_view(&textures, 400, 300, &camera);
    let on_the_shard = pixel_of(&view, [2.25, 0.25, 0.0], 400, 300);
    let beside_it = pixel_of(&view, [3.5, 0.9, 0.0], 400, 300);

    let picked = mesh_drawn_at(&textures.pickable, &view, on_the_shard, 400, 300);
    assert_eq!(picked.map(|mesh| mesh.path.as_str()), Some("/World/Shard"));
    assert_eq!(
        mesh_drawn_at(&textures.pickable, &view, beside_it, 400, 300),
        None
    );
}

#[test]
fn of_two_meshes_under_a_point_the_nearer_is_picked() {
    let mut drawing = a_drawing();
    let mut nearer = drawing.meshes[0].clone();
    nearer.path = "/World/Nearer".to_owned();
    nearer.world = Mat4d::translation([2.0, 0.0, 1.0]);
    drawing.meshes.push(nearer);
    let textures = DrawingTextures::of(&drawing, None);
    for (eye_z, expected) in [(5.0, "/World/Nearer"), (-5.0, "/World/Shard")] {
        let camera = a_view_camera_at([2.3, 0.3, eye_z], [2.3, 0.3, 0.5]);
        let view = editor_drawing_view(&textures, 400, 300, &camera);
        let picked = mesh_drawn_at(&textures.pickable, &view, [200.0, 150.0], 400, 300);
        assert_eq!(picked.map(|mesh| mesh.path.as_str()), Some(expected));
    }
}

#[test]
fn a_meshs_pivot_and_axes_are_its_own_origin_and_axes_in_the_stage() {
    let mut drawing = a_drawing();
    drawing.meshes[0].world = Mat4d::scale([2.0, 2.0, 2.0])
        * Mat4d::rotation_z(std::f64::consts::FRAC_PI_2)
        * Mat4d::translation([2.0, 1.0, 0.0]);
    let textures = DrawingTextures::of(&drawing, None);
    let PivotAndAxes { pivot, axes } = textures.pickable[0].pivot_and_axes();
    let close = |got: Vec3d, want: [f64; 3]| (got - Vec3d::from(want)).length() < 1e-9;
    assert!(close(pivot, [2.0, 1.0, 0.0]), "{pivot:?}");
    assert!(close(axes[0], [0.0, 1.0, 0.0]), "{axes:?}");
    assert!(close(axes[1], [-1.0, 0.0, 0.0]), "{axes:?}");
    assert!(close(axes[2], [0.0, 0.0, 1.0]), "{axes:?}");
}
