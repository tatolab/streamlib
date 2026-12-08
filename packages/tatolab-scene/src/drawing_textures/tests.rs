// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::scene_drawing::{
    DrawnBackground, DrawnBlendShapes, DrawnCamera, DrawnCard, DrawnLight, DrawnLightKind,
    DrawnMaterial, DrawnMesh, DrawnTexture, TextureTexels,
};
use openusd::gf::Vec3d;

pub(super) fn texel(texture: &FloatTexture, index: usize) -> [f32; 4] {
    std::array::from_fn(|component| texture.texels[index * 4 + component])
}

pub(super) fn a_read_of(texture: usize, channel: TextureChannel) -> TextureRead {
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
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].into(),
            normals: vec![[0.0, 0.0, 1.0]; 3].into(),
            texture_coordinates: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]].into(),
            material: Some(0),
            display_color: [0.5, 0.5, 0.5],
            double_sided: true,
            corner_points: Vec::new().into(),
            blend_shapes: None,
            skin: None,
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
                texels: TextureTexels::Rgba8(vec![10; 4 * 2 * 4].into()),
            },
            DrawnTexture {
                path: "b.png".to_owned(),
                width: 2,
                height: 4,
                texels: TextureTexels::Rgba8(vec![200; 2 * 4 * 4].into()),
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

fn corner(textures: &DrawingTextures, index: usize) -> &[f32] {
    &textures.vertices.floats[index * FLOATS_PER_CORNER..(index + 1) * FLOATS_PER_CORNER]
}

#[test]
fn each_corner_holds_its_position_mesh_normal_coordinates_its_triangles_front_and_its_point() {
    let textures = DrawingTextures::of(&a_drawing(), EarlierLayout::default());
    assert_eq!(textures.corner_count, 3);
    assert_eq!(textures.vertices.floats.len(), 3 * FLOATS_PER_CORNER);
    assert_eq!(
        corner(&textures, 1),
        [
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            1.0,
            0.0,
            0.0,
            0.0,
            1.0,
            FACES_OF_THE_MESH,
            0.0
        ]
    );
    assert_eq!(corner(&textures, 2)[7..9], [0.0, 1.0]);
    let bounds = textures.bounds.unwrap();
    assert_eq!(bounds.min(), [2.0, 0.0, 0.0].into());
    assert_eq!(bounds.max(), [3.0, 1.0, 0.0].into());
}

#[test]
fn a_mesh_record_holds_its_transforms_its_material_and_its_colour() {
    let textures = DrawingTextures::of(&a_drawing(), EarlierLayout::default());
    assert_eq!(texel(&textures.records, 3), [2.0, 0.0, 0.0, 1.0]);
    assert_eq!(texel(&textures.records, 4), [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(texel(&textures.records, 7), [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(texel(&textures.records, 8), [0.5, 0.5, 0.5, 0.0]);
    assert_eq!(textures.first_material_texel, TEXELS_PER_MESH);
}

#[test]
fn a_material_record_holds_each_input_as_a_value_or_a_texture_read() {
    let textures = DrawingTextures::of(&a_drawing(), EarlierLayout::default());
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
    let textures = DrawingTextures::of(&a_drawing(), EarlierLayout::default());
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
    let textures = DrawingTextures::of(&a_drawing(), EarlierLayout::default());
    let (width, height) = (textures.atlas.width, textures.atlas.height);
    let AtlasTexels::Rgba8(rgba) = &textures.atlas.texels else {
        panic!("an atlas of eight-bit textures is eight bits a channel");
    };
    assert_eq!(rgba.len(), (width * height * 4) as usize);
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
            assert_eq!(rgba[at], 200, "({column}, {row})");
        }
    }
    let (x, y, w, h) = pixel_box(rectangles[0]);
    for row in y..y + h {
        for column in x..x + w {
            assert_eq!(rgba[((row * width + column) * 4) as usize], 10);
        }
    }
}

#[test]
fn a_drawing_of_the_same_textures_keeps_the_earlier_atlas_and_one_of_others_packs_anew() {
    let first = DrawingTextures::of(&a_drawing(), EarlierLayout::default());
    let again = DrawingTextures::of(
        &a_drawing(),
        EarlierLayout {
            atlas: Some(Arc::clone(&first.atlas)),
            ..EarlierLayout::default()
        },
    );
    assert!(Arc::ptr_eq(&first.atlas, &again.atlas));
    let mut other = a_drawing();
    other.textures.pop();
    let repacked = DrawingTextures::of(
        &other,
        EarlierLayout {
            atlas: Some(Arc::clone(&first.atlas)),
            ..EarlierLayout::default()
        },
    );
    assert_ne!(repacked.atlas.generation, first.atlas.generation);
}

#[test]
fn a_texture_too_large_for_the_atlas_is_shrunk() {
    let large = DrawnTexture {
        path: "large.png".to_owned(),
        width: 4096,
        height: 16,
        texels: TextureTexels::Rgba8(vec![7; 4096 * 16 * 4].into()),
    };
    let packed = atlas::packed(std::slice::from_ref(&large));
    let [_, _, width, height] = packed.rectangles[0];
    // A rectangle runs from the centre of a texture's first texel to that of its last.
    assert_eq!(
        (
            (width * packed.width as f32).round() + 1.0,
            (height * packed.height as f32).round() + 1.0
        ),
        (2048.0, 8.0)
    );
}

#[test]
fn each_texture_starts_on_a_block_its_gutter_fills_with_its_texels_as_they_repeat() {
    let pair = DrawnTexture {
        path: "pair.png".to_owned(),
        width: 2,
        height: 1,
        texels: TextureTexels::Rgba8(vec![10, 20, 30, 255, 40, 50, 60, 255].into()),
    };
    let packed = atlas::packed(&[
        pair.clone(),
        DrawnTexture {
            path: "other.png".to_owned(),
            ..pair
        },
    ]);
    let AtlasTexels::Rgba8(rgba) = &packed.texels else {
        panic!("an eight-bit atlas")
    };
    let gutter = atlas::ATLAS_GUTTER as usize;
    let texel = |x: usize, y: usize| {
        let at = (y * packed.width as usize + x) * 4;
        rgba[at..at + 4].to_vec()
    };
    for [left, top, _, _] in &packed.rectangles {
        let x = (left * packed.width as f32 - 0.5).round() as usize;
        let y = (top * packed.height as f32 - 0.5).round() as usize;
        assert_eq!(
            (x % gutter, y % gutter),
            (0, 0),
            "a texture starts on a block"
        );
        assert_eq!(texel(x, y), [10, 20, 30, 255]);
        assert_eq!(
            texel(x - 1, y),
            [40, 50, 60, 255],
            "left of it lies its right edge"
        );
        assert_eq!(
            texel(x + 2, y),
            [10, 20, 30, 255],
            "right of it its left edge again"
        );
        assert_eq!(
            texel(x + 1, y - gutter),
            [40, 50, 60, 255],
            "above it its one row again"
        );
        assert_eq!(
            texel(x - gutter, y + gutter),
            [10, 20, 30, 255],
            "the corners too"
        );
    }
    assert_eq!(1 << (atlas::ATLAS_MIP_LEVELS - 1), atlas::ATLAS_GUTTER);
}

#[test]
fn a_float_texture_makes_the_atlas_float_and_keeps_its_values_above_one() {
    let half = |value: f32| half::f16::from_f32(value).to_bits();
    let bright = DrawnTexture {
        path: "bright.exr".to_owned(),
        width: 1,
        height: 1,
        texels: TextureTexels::Rgba16Float(
            vec![half(6.5), half(0.25), half(40.0), half(1.0)].into(),
        ),
    };
    let plain = DrawnTexture {
        path: "plain.png".to_owned(),
        width: 1,
        height: 1,
        texels: TextureTexels::Rgba8(vec![255, 51, 0, 255].into()),
    };
    let packed = atlas::packed(&[bright, plain]);
    assert_eq!(packed.texels.format_name(), "rgba16_float");
    let AtlasTexels::Rgba16Float(halves) = &packed.texels else {
        panic!("an atlas holding a float texture is float");
    };
    let texel_at = |rectangle: [f32; 4]| {
        let x = (rectangle[0] * packed.width as f32 - 0.5).round() as usize;
        let y = (rectangle[1] * packed.height as f32 - 0.5).round() as usize;
        let at = (y * packed.width as usize + x) * 4;
        halves[at..at + 4]
            .iter()
            .map(|&bits| half::f16::from_bits(bits).to_f32())
            .collect::<Vec<_>>()
    };
    assert_eq!(texel_at(packed.rectangles[0]), [6.5, 0.25, 40.0, 1.0]);
    let plain_texel = texel_at(packed.rectangles[1]);
    for (got, want) in plain_texel.iter().zip([1.0, 0.2, 0.0, 1.0]) {
        assert!((got - want).abs() < 1e-3, "{plain_texel:?}");
    }
    assert_eq!(packed.texels.bytes().len(), halves.len() * 2);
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
    let textures = DrawingTextures::of(&a_drawing(), EarlierLayout::default());
    let view = drawing_view(&textures, 1280, 720, None, None);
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
    let textures = DrawingTextures::of(&a_drawing(), EarlierLayout::default());
    let first = textures.bounds.unwrap();
    let one = Vec3d::from([1.0; 3]);
    let moved = Range3d::new(first.min() + one, first.max() + one);
    let kept = drawing_view(&textures, 1280, 720, Some(first), None);
    let reframed = drawing_view(&textures, 1280, 720, Some(moved), None);
    assert_eq!(kept, drawing_view(&textures, 1280, 720, None, None));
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
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let view = drawing_view(&textures, 600, 400, None, None);
    assert_eq!(view.forward, [0.0, 0.0, -1.0]);
    let ahead = device_coordinates(&view, [2.5, 0.5, 0.0]);
    assert!(ahead[0].abs() < 1e-5 && ahead[1].abs() < 1e-5, "{ahead:?}");
    // Vulkan's y points down, so a point above the centre lands at a negative y.
    assert!(device_coordinates(&view, [2.5, 1.0, 0.0])[1] < 0.0);
    // The depths drawn hug the scene: its one depth sits well inside them.
    assert!(view.near > 9.0 && view.far < 11.0, "{view:?}");
}

#[test]
fn a_drawing_with_more_triangles_than_drawn_is_refused_saying_how_many_are_drawn() {
    let drawing = a_drawing();
    assert!(DrawingTextures::check_it_fits(&drawing, 1, 1).is_ok());
    let refused = DrawingTextures::check_it_fits(&drawing, 0, 1).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "the scene has 1 triangles, more than the 0 the Scene Render draws"
    );
}

#[test]
fn a_drawing_with_more_records_than_fit_is_refused_saying_how_many_fit() {
    let refused = DrawingTextures::check_it_fits(&a_drawing(), 1, 0).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "the scene's meshes, materials and lights take {} texels, more than the 0 the Scene \
             Render draws from",
            TEXELS_PER_MESH + TEXELS_PER_MATERIAL + TEXELS_PER_LIGHT
        )
    );
}

/// A corner's triangle front in the stage, as the vertex stage takes it: through the transform
/// its mesh's normals take, rows 4 to 6 of the mesh's record.
fn front_in_the_stage(textures: &DrawingTextures, index: usize) -> [f32; 3] {
    let front = &corner(textures, index)[9..12];
    std::array::from_fn(|axis| {
        (0..3)
            .map(|row| front[row] * texel(&textures.records, 4 + row)[axis])
            .sum()
    })
}

#[test]
fn a_triangles_front_under_a_mirroring_transform_stays_on_the_side_its_corners_wind_around() {
    let mut drawing = a_drawing();
    drawing.meshes[0].world = Mat4d::scale([-1.0, 1.0, 1.0]);
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    // Mirrored in X, the corners land at (0, 0), (-1, 0) and (0, 1): clockwise seen from +Z,
    // their stage-space cross product pointing down -Z, and their front still facing +Z.
    assert_eq!(front_in_the_stage(&textures, 0), [0.0, 0.0, 1.0]);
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
    DrawingTextures::of(&drawing, EarlierLayout::default())
}

#[test]
fn a_camera_frame_wider_than_the_picture_is_fitted_across_it() {
    // Four units across and two down, in a square picture: the width fits, as a viewer fits it.
    let textures = through_an_orthographic_camera(4.0, 2.0, [0.1, 100.0]);
    let view = drawing_view(&textures, 400, 400, None, None);
    let edge = device_coordinates(&view, [2.5 + 2.0, 0.5, 0.0]);
    assert!((edge[0] - 1.0).abs() < 1e-5, "{edge:?}");
    let top = device_coordinates(&view, [2.5, 0.5 + 2.0, 0.0]);
    assert!((top[1] + 1.0).abs() < 1e-5, "{top:?}");
}

#[test]
fn a_scene_outside_the_camera_clip_range_stays_clipped() {
    // The scene sits ten units ahead; the camera draws from one to five.
    let textures = through_an_orthographic_camera(4.0, 4.0, [1.0, 5.0]);
    let view = drawing_view(&textures, 400, 400, None, None);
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
    let view = drawing_view(
        &DrawingTextures::of(&drawing, EarlierLayout::default()),
        600,
        400,
        None,
        None,
    );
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
        let view = drawing_view(&textures, 400, 400, None, None);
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
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let stage_view = drawing_view(&textures, 600, 400, None, None);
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
    assert_eq!(drawing_view(&textures, 600, 400, None, None), stage_view);
    assert_eq!(stage_view.forward, [0.0, 0.0, -1.0]);
}

#[test]
fn the_view_and_projection_multiply_to_the_matrix_the_shader_reads() {
    let textures = DrawingTextures::of(&a_drawing(), EarlierLayout::default());
    let camera = a_view_camera_at([4.0, 3.0, 6.0], [2.0, 0.0, 0.0]);
    let view = editor_drawing_view(&textures, 640, 360, &camera);
    let product = view.view * view.projection;
    for (column, numbers) in view.clip_columns.iter().enumerate() {
        for (row, number) in numbers.iter().enumerate() {
            assert!((f64::from(*number) - product[(row, column)]).abs() < 1e-5);
        }
    }
}

/// `a_drawing` with a camera card standing 1 along Z, 2 tall, beside a second card that casts
/// no shadow.
fn a_drawing_with_cards() -> SceneDrawing {
    let card = |path: &str, z: f64, cast_shadow: bool| DrawnCard {
        path: path.to_owned(),
        world: Mat4d::translation([0.0, 0.0, z]),
        height: 2.0,
        relief: 0.25,
        cast_shadow,
    };
    SceneDrawing {
        cards: vec![
            card("/World/Presenter", 1.0, true),
            card("/World/Guest", 3.0, false),
        ],
        ..a_drawing()
    }
}

fn mesh_record(textures: &DrawingTextures, record: usize, texel_within: usize) -> [f32; 4] {
    texel(&textures.records, record * TEXELS_PER_MESH + texel_within)
}

#[test]
fn each_camera_card_is_a_grid_after_the_meshes_and_each_shadow_is_drawn_last() {
    let textures = DrawingTextures::of(&a_drawing_with_cards(), EarlierLayout::default());

    assert_eq!(textures.corner_count, 3 + 3 * CORNERS_PER_CARD);
    assert_eq!(textures.card_paths, ["/World/Presenter", "/World/Guest"]);
    assert_eq!(
        textures.mesh_paths,
        [
            "/World/Shard",
            "/World/Presenter",
            "/World/Guest",
            "/World/Presenter"
        ],
        "the shadow names the card it falls from"
    );
    assert_eq!(mesh_record(&textures, 1, 7), [-1.0, 1.0, 1.0, 0.25]);
    assert_eq!(mesh_record(&textures, 2, 7), [-1.0, 1.0, 2.0, 0.25]);
    assert_eq!(
        mesh_record(&textures, 3, 7),
        [-1.0, 1.0, -1.0, 0.25],
        "the only shadow is the first card's, as its negated number"
    );
    assert_eq!(mesh_record(&textures, 1, 3), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(textures.first_material_texel, 4 * TEXELS_PER_MESH);
}

#[test]
fn a_card_stands_on_its_origin_as_tall_as_its_height_with_its_video_upright() {
    let textures = DrawingTextures::of(&a_drawing_with_cards(), EarlierLayout::default());
    let first_corner_of_the_card = 3;
    let corners = || {
        (first_corner_of_the_card..first_corner_of_the_card + CORNERS_PER_CARD)
            .map(|index| corner(&textures, index))
    };

    for corner in corners() {
        assert_eq!(corner[3], 1.0, "every corner is the card's");
        assert_eq!(corner[4..7], [0.0, 0.0, 1.0], "it faces +Z in a Y-up stage");
        let front = &corner[9..12];
        assert!(
            front[0] == 0.0 && front[1] == 0.0 && front[2] > 0.0,
            "{front:?}"
        );
    }
    let across = corners().map(|corner| corner[0]);
    let up = corners().map(|corner| corner[1]);
    assert_eq!(across.clone().fold(f32::MAX, f32::min), -1.0);
    assert_eq!(across.fold(f32::MIN, f32::max), 1.0);
    assert_eq!(up.clone().fold(f32::MAX, f32::min), 0.0);
    assert_eq!(up.fold(f32::MIN, f32::max), 2.0);
    let lowest_left = corners()
        .find(|corner| corner[0] == -1.0 && corner[1] == 0.0)
        .unwrap();
    assert_eq!(lowest_left[7..9], [0.0, 0.0]);
    let highest_right = corners()
        .find(|corner| corner[0] == 1.0 && corner[1] == 2.0)
        .unwrap();
    assert_eq!(highest_right[7..9], [1.0, 1.0]);
}

#[test]
fn a_card_in_a_z_up_stage_stands_along_z_and_faces_minus_y() {
    let drawing = SceneDrawing {
        up_axis: UpAxis::Z,
        ..a_drawing_with_cards()
    };
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    let corners: Vec<&[f32]> = (3..3 + CORNERS_PER_CARD)
        .map(|index| corner(&textures, index))
        .collect();
    assert!(
        corners
            .iter()
            .all(|corner| corner[1] == 0.0 && corner[4..7] == [0.0, -1.0, 0.0])
    );
    assert_eq!(
        corners
            .iter()
            .map(|corner| corner[2])
            .fold(f32::MIN, f32::max),
        2.0
    );
}

#[test]
fn a_shadow_is_left_out_of_the_bounds_the_scene_is_framed_by() {
    let mut drawing = a_drawing_with_cards();
    let with_shadow = DrawingTextures::of(&drawing, EarlierLayout::default())
        .bounds
        .unwrap();
    drawing.cards[0].cast_shadow = false;
    let without = DrawingTextures::of(&drawing, EarlierLayout::default())
        .bounds
        .unwrap();

    assert_eq!(with_shadow, without);
    assert_eq!(with_shadow.max().y, 2.0);
}

#[test]
fn the_bounds_reach_as_wide_as_a_wide_video_and_as_far_out_as_a_cards_relief() {
    let bounds = DrawingTextures::of(&a_drawing_with_cards(), EarlierLayout::default())
        .bounds
        .unwrap();

    let half_width = 2.0 * f64::from(CARD_WIDEST_ASPECT) / 2.0;
    assert!((bounds.min().x + half_width).abs() < 1e-6, "{bounds:?}");
    assert!(
        (bounds.max().z - 3.25).abs() < 1e-6,
        "the far card's relief: {bounds:?}"
    );
}

#[test]
fn the_check_counts_each_card_and_the_shadow_of_each_that_casts_one() {
    let drawing = a_drawing_with_cards();
    let triangles = (3 + 3 * CORNERS_PER_CARD) / 3;

    DrawingTextures::check_it_fits(&drawing, triangles, usize::MAX).unwrap();
    let refusal = DrawingTextures::check_it_fits(&drawing, triangles - 1, usize::MAX).unwrap_err();
    assert!(
        matches!(refusal, SceneRefusal::TooLargeToDraw { .. }),
        "{refusal}"
    );
}

/// `a_drawing_with_cards` with a camera background and a head occluder, a triangle 5 along Z.
fn a_face_filter_drawing() -> SceneDrawing {
    SceneDrawing {
        backgrounds: vec![DrawnBackground {
            path: "/World/Video".to_owned(),
        }],
        occluders: vec![DrawnMesh {
            path: "/World/Face/Head".to_owned(),
            world: Mat4d::translation([0.0, 0.0, 5.0]),
            ..a_drawing().meshes[0].clone()
        }],
        ..a_drawing_with_cards()
    }
}

#[test]
fn a_background_is_drawn_first_then_each_occluder_then_the_meshes_and_cards() {
    let textures = DrawingTextures::of(&a_face_filter_drawing(), EarlierLayout::default());

    assert_eq!(
        textures.mesh_paths,
        [
            "/World/Video",
            "/World/Face/Head",
            "/World/Shard",
            "/World/Presenter",
            "/World/Guest",
            "/World/Presenter"
        ]
    );
    assert_eq!(
        textures.card_paths,
        ["/World/Presenter", "/World/Guest", "/World/Video"],
        "a background is numbered after the cards"
    );
    let background = GRID_KIND_BACKGROUND as f32;
    let occluder = GRID_KIND_OCCLUDER as f32;
    assert_eq!(
        mesh_record(&textures, 0, 7)[2],
        3.0,
        "the background's number"
    );
    assert_eq!(mesh_record(&textures, 0, 8)[3], background);
    assert_eq!(mesh_record(&textures, 1, 7)[2], 0.0);
    assert_eq!(mesh_record(&textures, 1, 8)[3], occluder);
    assert_eq!(mesh_record(&textures, 2, 8)[3], 0.0, "a mesh is a surface");
    assert_eq!(
        textures.corner_count,
        6 + 3 + 3 + 3 * CORNERS_PER_CARD,
        "the background's quad, the occluder's and the shard's triangle, and the cards"
    );
    assert_eq!(
        corner(&textures, 2)[7..9],
        [1.0, 1.0],
        "the quad's corners are its coordinates"
    );
}

#[test]
fn neither_a_background_nor_an_occluder_is_framed() {
    let with_both = DrawingTextures::of(&a_face_filter_drawing(), EarlierLayout::default())
        .bounds
        .unwrap();
    let without = DrawingTextures::of(&a_drawing_with_cards(), EarlierLayout::default())
        .bounds
        .unwrap();

    assert_eq!(with_both, without);
}

#[test]
fn the_check_counts_each_background_and_occluder() {
    let drawing = a_face_filter_drawing();
    let triangles = (6 + 3 + 3 + 3 * CORNERS_PER_CARD) / 3;

    DrawingTextures::check_it_fits(&drawing, triangles, usize::MAX).unwrap();
    let refusal = DrawingTextures::check_it_fits(&drawing, triangles - 1, usize::MAX).unwrap_err();
    assert!(
        matches!(refusal, SceneRefusal::TooLargeToDraw { .. }),
        "{refusal}"
    );
}

/// `a_drawing` with its triangle given two blend shapes over its three points, weighed at a
/// quarter and a half, and five more shapes at nothing, so its weights fill two texels.
pub(super) fn a_drawing_with_blend_shapes() -> SceneDrawing {
    let mut drawing = a_drawing();
    let mesh = &mut drawing.meshes[0];
    mesh.corner_points = vec![2, 0, 1].into();
    let mut offsets = vec![[0.0; 3]; 7 * 3];
    offsets[0] = [0.0, 1.0, 0.0];
    offsets[3 + 2] = [3.0, 0.0, 0.0];
    let mut normal_offsets = vec![[0.0; 3]; 7 * 3];
    normal_offsets[0] = [0.0, 0.0, -1.0];
    mesh.blend_shapes = Some(DrawnBlendShapes {
        names: (0..7).map(|shape| format!("shape{shape}")).collect(),
        point_count: 3,
        offsets: offsets.into(),
        normal_offsets: normal_offsets.into(),
        weights: vec![0.25, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0],
    });
    drawing
}

#[test]
fn each_corner_names_the_point_it_is_at_and_a_mesh_record_where_its_blend_shapes_are() {
    let textures = DrawingTextures::of(&a_drawing_with_blend_shapes(), EarlierLayout::default());

    let points: Vec<f32> = (0..3)
        .map(|index| corner(&textures, index)[FLOATS_PER_CORNER - 1])
        .collect();
    assert_eq!(points, [2.0, 0.0, 1.0]);
    let weights_at = textures.first_light_texel + TEXELS_PER_LIGHT;
    assert_eq!(
        texel(&textures.records, 9),
        [0.0, 3.0, 7.0, weights_at as f32]
    );
    assert_eq!(texel(&textures.records, weights_at), [0.25, 0.5, 0.0, 0.0]);
    assert_eq!(texel(&textures.records, weights_at + 1), [0.0; 4]);
    let deformation = |shape: usize, point: usize, which: usize| {
        texel(
            &textures.deformations.texture,
            (shape * 3 + point) * TEXELS_PER_BLEND_SHAPE_POINT + which,
        )
    };
    assert_eq!(deformation(0, 0, 0), [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(deformation(0, 0, 1), [0.0, 0.0, -1.0, 0.0]);
    assert_eq!(deformation(1, 2, 0), [3.0, 0.0, 0.0, 0.0]);
    assert_eq!(deformation(1, 2, 1), [0.0; 4]);
}

#[test]
fn a_mesh_without_blend_shapes_has_none_in_its_record() {
    let textures = DrawingTextures::of(&a_drawing(), EarlierLayout::default());

    assert_eq!(texel(&textures.records, 9), [0.0; 4]);
}

#[test]
fn a_drawing_of_the_same_blend_shapes_keeps_the_earlier_deformations_whatever_their_weights() {
    let first = DrawingTextures::of(&a_drawing_with_blend_shapes(), EarlierLayout::default());
    let mut reweighed = a_drawing_with_blend_shapes();
    reweighed.meshes[0].blend_shapes.as_mut().unwrap().weights[0] = 1.0;

    let again = DrawingTextures::of(
        &reweighed,
        EarlierLayout {
            deformations: Some(Arc::clone(&first.deformations)),
            ..EarlierLayout::default()
        },
    );
    let other = DrawingTextures::of(
        &a_drawing(),
        EarlierLayout {
            deformations: Some(Arc::clone(&first.deformations)),
            ..EarlierLayout::default()
        },
    );

    assert!(Arc::ptr_eq(&first.deformations, &again.deformations));
    assert_ne!(first.records, again.records);
    assert_ne!(other.deformations.generation, first.deformations.generation);
}

#[test]
fn the_check_refuses_more_blend_shape_texels_than_the_deformations_texture_holds() {
    let mut drawing = a_drawing();
    // Three shapes over 700 points take 4,200 texels, more than one row of the texture holds.
    drawing.meshes[0].blend_shapes = Some(DrawnBlendShapes {
        names: vec!["a".to_owned(), "b".to_owned(), "c".to_owned()],
        point_count: 700,
        offsets: vec![[0.0; 3]; 3 * 700].into(),
        normal_offsets: vec![[0.0; 3]; 3 * 700].into(),
        weights: vec![0.0; 3],
    });

    DrawingTextures::check_it_fits(&drawing, usize::MAX, 2).unwrap();
    let refusal = DrawingTextures::check_it_fits(&drawing, usize::MAX, 1).unwrap_err();
    assert!(
        matches!(
            refusal,
            SceneRefusal::TooManyDeformationsToDraw {
                texels: 4200,
                most: 4096
            }
        ),
        "{refusal}"
    );
}

/// A camera placed elsewhere, as at another time code, keeps the stage camera's lens and looks
/// from where it was placed; a stage without a camera frames itself whatever is passed.
#[test]
fn the_stage_camera_placed_elsewhere_looks_from_there_through_its_own_lens() {
    let camera_at = |world: Mat4d| DrawnCamera {
        path: "/World/Camera".to_owned(),
        world,
        orthographic: false,
        focal_length: 50.0,
        horizontal_aperture: 36.0,
        vertical_aperture: 24.0,
        clipping_range: [0.1, 1000.0],
    };
    let placed = Mat4d::translation([1.0, 2.0, 30.0]);
    let mut drawing = a_drawing();
    drawing.camera = Some(camera_at(Mat4d::translation([2.5, 0.5, 0.5])));
    let found_elsewhere = DrawingTextures::of(&drawing, EarlierLayout::default());
    drawing.camera = Some(camera_at(placed));
    let found_there = DrawingTextures::of(&drawing, EarlierLayout::default());
    assert_eq!(
        drawing_view(&found_elsewhere, 600, 400, None, Some(placed)),
        drawing_view(&found_there, 600, 400, None, None)
    );

    let mut no_camera = a_drawing();
    no_camera.camera = None;
    let framed = DrawingTextures::of(&no_camera, EarlierLayout::default());
    assert_eq!(
        drawing_view(&framed, 600, 400, None, Some(placed)),
        drawing_view(&framed, 600, 400, None, None)
    );
}

#[test]
fn a_float_texture_shrunk_to_fit_keeps_its_values_above_one() {
    let half = |value: f32| half::f16::from_f32(value).to_bits();
    let bright = DrawnTexture {
        path: "bright.exr".to_owned(),
        width: 4096,
        height: 16,
        texels: TextureTexels::Rgba16Float(
            [6.5, 0.25, 40.0, 1.0].map(half).repeat(4096 * 16).into(),
        ),
    };
    let packed = atlas::packed(std::slice::from_ref(&bright));
    let AtlasTexels::Rgba16Float(halves) = &packed.texels else {
        panic!("a float atlas")
    };
    let [left, top, _, _] = packed.rectangles[0];
    let x = (left * packed.width as f32 - 0.5).round() as usize;
    let y = (top * packed.height as f32 - 0.5).round() as usize;
    let at = (y * packed.width as usize + x) * 4;
    let texel: Vec<f32> = halves[at..at + 4]
        .iter()
        .map(|&bits| half::f16::from_bits(bits).to_f32())
        .collect();
    assert_eq!(texel, [6.5, 0.25, 40.0, 1.0]);
}
