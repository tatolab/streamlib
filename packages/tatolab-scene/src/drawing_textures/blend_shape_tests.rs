// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::tests::{a_drawing, corner, texel};
use super::*;
use crate::scene_drawing::DrawnBlendShapes;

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
        .map(|index| corner(&textures, index)[FACES_OFFSET + 1])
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
    let mut of_another_generation = a_drawing_with_blend_shapes();
    of_another_generation.geometry_generation = Some(7);
    let renamed = DrawingTextures::of(
        &of_another_generation,
        EarlierLayout {
            deformations: Some(Arc::clone(&first.deformations)),
            ..EarlierLayout::default()
        },
    );

    assert!(Arc::ptr_eq(&first.deformations, &again.deformations));
    assert_eq!(
        renamed.deformations.generation,
        first.deformations.generation
    );
    assert!(
        renamed
            .deformations
            .is_laid_out_from(&of_another_generation),
        "the next drawing of that generation lays none out"
    );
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
    drawing.cameras = vec![camera_at(Mat4d::translation([2.5, 0.5, 0.5]))];
    let found_elsewhere = DrawingTextures::of(&drawing, EarlierLayout::default());
    drawing.cameras = vec![camera_at(placed)];
    let found_there = DrawingTextures::of(&drawing, EarlierLayout::default());
    assert_eq!(
        drawing_view(&found_elsewhere, 600, 400, None, Some(placed), None, None),
        drawing_view(&found_there, 600, 400, None, None, None, None)
    );

    let mut no_camera = a_drawing();
    no_camera.cameras.clear();
    let framed = DrawingTextures::of(&no_camera, EarlierLayout::default());
    assert_eq!(
        drawing_view(&framed, 600, 400, None, Some(placed), None, None),
        drawing_view(&framed, 600, 400, None, None, None, None)
    );
}
