// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::blend_shape_tests::a_drawing_with_blend_shapes;
use super::tests::texel;
use super::*;
use crate::scene_drawing::{DrawnSkin, INFLUENCES_PER_POINT};

/// `a_drawing_with_blend_shapes` with its triangle skinned to two joints: the first standing
/// where it was bound, the second moved one along X and turned a quarter about Z.
fn a_drawing_with_a_skin() -> SceneDrawing {
    let mut drawing = a_drawing_with_blend_shapes();
    let turned = Mat4d::from([
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 1.0],
    ]);
    drawing.meshes[0].skin = Some(DrawnSkin {
        skeleton: "/Character/Skeleton".to_owned(),
        joint_indices: vec![[0; INFLUENCES_PER_POINT], [0, 1, 0, 0], [1, 0, 0, 0]].into(),
        joint_weights: vec![
            [1.0, 0.0, 0.0, 0.0],
            [0.75, 0.25, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
        ]
        .into(),
        joint_transforms: vec![Mat4d::IDENTITY, turned],
    });
    drawing
}

#[test]
fn a_skinned_mesh_record_names_its_points_joints_after_its_blend_shapes_and_its_joints_after_the_weights()
 {
    let textures = DrawingTextures::of(&a_drawing_with_a_skin(), EarlierLayout::default());

    let weights_at = textures.first_light_texel + TEXELS_PER_LIGHT;
    // Seven blend shapes' weights take two texels; the joints follow them.
    let joints_at = weights_at + 2;
    // Seven blend shapes over three points take 42 texels; the skin's points follow them.
    let points_at = 7 * 3 * TEXELS_PER_BLEND_SHAPE_POINT;
    assert_eq!(
        texel(&textures.records, 10),
        [points_at as f32, 2.0, joints_at as f32, 0.0]
    );
    let deformation = |index: usize| texel(&textures.deformations.texture, points_at + index);
    assert_eq!(deformation(2), [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(deformation(3), [0.75, 0.25, 0.0, 0.0]);
    assert_eq!(deformation(4), [1.0, 0.0, 0.0, 0.0]);
    // Each joint as the first three columns of its transform, which multiplies a row.
    assert_eq!(texel(&textures.records, joints_at), [1.0, 0.0, 0.0, 0.0]);
    let turned = joints_at + TEXELS_PER_JOINT;
    assert_eq!(texel(&textures.records, turned), [0.0, -1.0, 0.0, 1.0]);
    assert_eq!(texel(&textures.records, turned + 1), [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(texel(&textures.records, turned + 2), [0.0, 0.0, 1.0, 0.0]);
}

#[test]
fn a_mesh_without_a_skin_has_none_in_its_record() {
    let textures = DrawingTextures::of(&a_drawing_with_blend_shapes(), EarlierLayout::default());

    assert_eq!(texel(&textures.records, 10), [0.0; 4]);
}

#[test]
fn a_drawing_of_the_same_skin_posed_anew_keeps_the_earlier_deformations() {
    let first = DrawingTextures::of(&a_drawing_with_a_skin(), EarlierLayout::default());
    let mut posed = a_drawing_with_a_skin();
    posed.meshes[0].skin.as_mut().unwrap().joint_transforms[1] = Mat4d::IDENTITY;

    let again = DrawingTextures::of(
        &posed,
        EarlierLayout {
            deformations: Some(Arc::clone(&first.deformations)),
            ..EarlierLayout::default()
        },
    );

    assert!(Arc::ptr_eq(&first.deformations, &again.deformations));
    assert_ne!(first.records, again.records);
}

#[test]
fn the_check_counts_a_skins_points_and_joints() {
    let mut drawing = a_drawing_with_a_skin();
    drawing.meshes[0].blend_shapes = None;
    let skin = drawing.meshes[0].skin.as_mut().unwrap();
    // 2,100 points take 4,200 deformation texels, more than one row holds.
    skin.joint_indices = vec![[0; INFLUENCES_PER_POINT]; 2100].into();
    skin.joint_weights = vec![[1.0, 0.0, 0.0, 0.0]; 2100].into();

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

#[test]
fn a_drawing_of_the_same_geometry_generation_keeps_the_earlier_deformations_without_laying_them_out()
 {
    let mut first_drawing = a_drawing_with_a_skin();
    first_drawing.geometry_generation = Some(7);
    let first = DrawingTextures::of(&first_drawing, EarlierLayout::default());
    // Offsets that differ would be laid out anew; the generation says they cannot.
    let mut same_generation = first_drawing.clone();
    same_generation.meshes[0]
        .skin
        .as_mut()
        .unwrap()
        .joint_weights = vec![[0.5, 0.5, 0.0, 0.0]; 3].into();
    let mut next_generation = same_generation.clone();
    next_generation.geometry_generation = Some(8);

    let kept = DrawingTextures::of(
        &same_generation,
        EarlierLayout {
            deformations: Some(Arc::clone(&first.deformations)),
            ..EarlierLayout::default()
        },
    );
    let laid_out = DrawingTextures::of(
        &next_generation,
        EarlierLayout {
            deformations: Some(Arc::clone(&first.deformations)),
            ..EarlierLayout::default()
        },
    );

    assert!(Arc::ptr_eq(&first.deformations, &kept.deformations));
    assert_eq!(texel(&kept.records, 10), texel(&first.records, 10));
    assert!(!Arc::ptr_eq(&first.deformations, &laid_out.deformations));
}
