// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mesh whose blended material is partly transparent, and a camera card, see-through along its
//! soft edge, are drawn after the rest, so the color pass lays each over what shows through it.

use super::blend_shape_tests::a_drawing_with_blend_shapes;
use super::tests::{a_material, a_read_of, a_triangle, texel};
use super::*;
use crate::scene_drawing::{
    DrawnCard, GltfPbrInputs, GltfTransmission, MaterialShading, OpacityMode, TextureChannel,
};

/// The lenses, a cut-out leaf, a textured veil and the frame, in that order on the stage.
fn glasses() -> SceneDrawing {
    SceneDrawing {
        meshes: vec![
            a_triangle("/World/Lenses", Some(0)),
            a_triangle("/World/Leaf", Some(1)),
            a_triangle("/World/Veil", Some(2)),
            a_triangle("/World/Frame", Some(3)),
        ],
        materials: vec![
            a_material(MaterialInput::Value(0.3), 0.0),
            a_material(MaterialInput::Value(0.3), 0.5),
            a_material(MaterialInput::Texture(a_read_of(0, TextureChannel::R)), 0.0),
            a_material(MaterialInput::Value(1.0), 0.0),
        ],
        ..SceneDrawing::default()
    }
}

#[test]
fn a_partly_transparent_blended_mesh_is_drawn_after_the_opaque_ones_in_stage_order() {
    let textures = DrawingTextures::of(&glasses(), EarlierLayout::default());

    assert_eq!(
        *textures.mesh_paths,
        [
            "/World/Leaf",
            "/World/Frame",
            "/World/Lenses",
            "/World/Veil"
        ]
    );
}

#[test]
fn each_corner_names_the_record_of_its_mesh_where_that_mesh_is_drawn() {
    let textures = DrawingTextures::of(&glasses(), EarlierLayout::default());

    let mesh_of_corner = |corner: usize| record_of_corner(&textures, corner);
    assert_eq!(mesh_of_corner(0), 0.0, "the leaf, first");
    assert_eq!(mesh_of_corner(6), 2.0, "the lenses, after the frame");
    let lenses_material = texel(&textures.records, 2 * TEXELS_PER_MESH + 7)[0];
    assert_eq!(
        lenses_material, 0.0,
        "the lenses' record names their own material"
    );
}

#[test]
fn each_mesh_s_record_tells_how_wide_its_box_is_along_each_of_its_axes() {
    let textures = DrawingTextures::of(&glasses(), EarlierLayout::default());

    for (record, placed) in textures.placed_records.iter().enumerate() {
        let extents = texel(&textures.records, record * TEXELS_PER_MESH + 11);
        let (min, max) = (placed.local_bounds.min(), placed.local_bounds.max());
        let widths = [max.x - min.x, max.y - min.y, max.z - min.z].map(|width| width as f32);
        assert_eq!(extents[..3], widths, "record {record}");
    }
}

/// `drawing`'s mesh at `index`, made of `triangles`.
fn shaped_as(drawing: &mut SceneDrawing, index: usize, triangles: &[[[f32; 3]; 3]]) {
    let mesh = &mut drawing.meshes[index];
    mesh.normals = mesh.normals[..3].repeat(triangles.len()).into();
    mesh.texture_coordinates = mesh.texture_coordinates[..3].repeat(triangles.len()).into();
    mesh.tangents = mesh.tangents[..3].repeat(triangles.len()).into();
    mesh.positions = triangles.concat().into();
}

#[test]
fn a_mesh_s_record_tells_how_thick_it_is_however_it_leans_in_its_box() {
    let mut drawing = glasses();
    let sheet = [[0.0, 0.0, 0.0], [3.0, 2.0, 2.0], [0.0, 2.0, 2.0]];
    // The same sheet again a tenth farther along the way it faces, as the far side of a pane.
    let far_side = sheet.map(|[x, y, z]| [x, y - 0.0707107, z + 0.0707107]);
    shaped_as(&mut drawing, 0, &[sheet]);
    shaped_as(&mut drawing, 2, &[sheet, far_side]);
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    let thickness = |path: &str| {
        let record = textures.mesh_paths.iter().position(|each| each == path);
        let extents = texel(&textures.records, record.unwrap() * TEXELS_PER_MESH + 11);
        extents[0].min(extents[1]).min(extents[2]) * extents[3]
    };
    assert_eq!(thickness("/World/Lenses"), 0.0, "the sheet");
    let pane = thickness("/World/Veil");
    assert!((pane - 0.1).abs() < 1e-4, "the pane is {pane} thick");
}

#[test]
fn a_blended_mesh_driven_to_fully_opaque_is_drawn_in_stage_order_again() {
    let mut drawing = glasses();
    drawing.materials[0].opacity = MaterialInput::Value(1.0);

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    assert_eq!(
        textures.mesh_paths[..3],
        ["/World/Lenses", "/World/Leaf", "/World/Frame"]
    );
}

/// How far back the presenter's camera card stands behind the glasses.
const PRESENTER_DEPTH: f64 = -2.0;

/// The glasses before a presenter's camera card, which casts a shadow.
fn the_glasses_before_a_presenter() -> SceneDrawing {
    let mut drawing = glasses();
    drawing.cards = vec![DrawnCard {
        path: "/World/Presenter".to_owned(),
        world: Mat4d::translation([0.0, 0.0, PRESENTER_DEPTH]),
        height: 1.7,
        relief: 0.15,
        cast_shadow: true,
        shadow_strength: 1.0,
        video_gain: [1.0; 3],
    }];
    drawing
}

#[test]
fn a_camera_card_is_drawn_with_the_see_through_meshes_after_its_shadow() {
    let textures = DrawingTextures::of(&the_glasses_before_a_presenter(), EarlierLayout::default());

    assert_eq!(
        *textures.mesh_paths,
        [
            "/World/Leaf",
            "/World/Frame",
            "/World/Presenter",
            "/World/Lenses",
            "/World/Veil",
            "/World/Presenter"
        ]
    );
}

/// The see-through span `the_glasses_before_a_presenter`'s card is drawn in, the last.
fn the_presenters_corners(textures: &DrawingTextures) -> &SeeThroughCorners {
    textures
        .see_through
        .last()
        .expect("the card is drawn see-through, after the lenses and the veil")
}

#[test]
fn a_camera_card_names_its_corners_and_where_it_stands() {
    let textures = DrawingTextures::of(&the_glasses_before_a_presenter(), EarlierLayout::default());

    let card = the_presenters_corners(&textures);
    assert_eq!(card.first_corner + card.corner_count, textures.corner_count);
    assert!(
        (card.middle[2] - PRESENTER_DEPTH).abs() < 1e-9,
        "where the card stands: {card:?}"
    );
    let card_record = textures.mesh_paths.len() - 1;
    assert_eq!(textures.mesh_paths[card_record], "/World/Presenter");
    assert!(
        (card.first_corner..textures.corner_count)
            .all(|corner| record_of_corner(&textures, corner) == card_record as f32),
        "each of its corners names the card's record"
    );
}

#[test]
fn a_camera_card_is_laid_out_once_however_it_is_sided() {
    let textures = DrawingTextures::of(&the_glasses_before_a_presenter(), EarlierLayout::default());

    let card = the_presenters_corners(&textures);
    assert!(
        faces_of_each_corner(&textures)[card.first_corner..]
            .iter()
            .all(|&faces| faces == FACES_OF_THE_MESH),
        "a card is laid out once, its faces as its grid has them"
    );
}

/// The glasses with blend shapes on the lenses and on the frame, in that order on the stage.
fn glasses_with_blend_shapes() -> SceneDrawing {
    let mut drawing = glasses();
    let shapes = a_drawing_with_blend_shapes().meshes[0].blend_shapes.clone();
    drawing.meshes[0].blend_shapes = shapes.clone();
    drawing.meshes[3].blend_shapes = shapes;
    drawing.geometry_generation = Some(7);
    drawing
}

#[test]
fn a_see_through_meshs_deformations_stay_where_the_stage_order_lays_them_out() {
    let drawing = glasses_with_blend_shapes();
    let lenses_texels = 7 * 3 * TEXELS_PER_BLEND_SHAPE_POINT;

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    let blend_shapes_at = |drawn: usize| texel(&textures.records, drawn * TEXELS_PER_MESH + 9)[0];
    assert_eq!(textures.mesh_paths[1], "/World/Frame");
    assert_eq!(
        blend_shapes_at(1),
        lenses_texels as f32,
        "the frame's, after the lenses'"
    );
    assert_eq!(textures.mesh_paths[2], "/World/Lenses");
    assert_eq!(blend_shapes_at(2), 0.0, "the lenses', first");
}

#[test]
fn a_drawing_whose_see_through_mesh_turns_opaque_keeps_the_deformations_laid_out_before() {
    let mut drawing = glasses_with_blend_shapes();
    let before = DrawingTextures::of(&drawing, EarlierLayout::default());
    drawing.materials[0].opacity = MaterialInput::Value(1.0);

    let after = DrawingTextures::of(
        &drawing,
        EarlierLayout {
            deformations: Some(before.deformations.clone()),
            ..EarlierLayout::default()
        },
    );

    assert!(Arc::ptr_eq(&before.deformations, &after.deformations));
    assert_eq!(after.mesh_paths[0], "/World/Lenses", "drawn first now");
    assert_eq!(
        texel(&after.records, 9)[0],
        0.0,
        "and its deformations are still first"
    );
}

/// Fail-without-fix: the deformations of the meshes drawn before are kept, and the other mesh's
/// record names texels that hold none of its own.
#[test]
fn a_drawing_of_other_deformed_meshes_lays_the_deformations_out_again() {
    let mut drawing = glasses_with_blend_shapes();
    let before = DrawingTextures::of(&drawing, EarlierLayout::default());
    drawing.meshes[1].blend_shapes = drawing.meshes[0].blend_shapes.clone();

    let after = DrawingTextures::of(
        &drawing,
        EarlierLayout {
            deformations: Some(before.deformations.clone()),
            ..EarlierLayout::default()
        },
    );

    assert!(!Arc::ptr_eq(&before.deformations, &after.deformations));
}

#[test]
fn the_parts_of_a_mesh_share_its_deformations() {
    let whole = glasses_with_blend_shapes();
    let mut in_parts = whole.clone();
    let part = DrawnMesh {
        part: 1,
        ..in_parts.meshes[0].clone()
    };
    in_parts.meshes.insert(1, part);

    let whole = DrawingTextures::of(&whole, EarlierLayout::default());
    let in_parts = DrawingTextures::of(&in_parts, EarlierLayout::default());

    assert_eq!(in_parts.deformations.texture, whole.deformations.texture);
    let blend_shapes_at = |drawn: usize| texel(&in_parts.records, drawn * TEXELS_PER_MESH + 9)[0];
    let lenses: Vec<_> = (0..in_parts.mesh_paths.len())
        .filter(|&drawn| in_parts.mesh_paths[drawn] == "/World/Lenses")
        .map(blend_shapes_at)
        .collect();
    assert_eq!(lenses, [0.0, 0.0]);
}

/// Where in a corner's floats the index of its mesh's record is, after its position.
const RECORD_OFFSET: usize = 3;

/// The record `corner` of `textures` names.
fn record_of_corner(textures: &DrawingTextures, corner: usize) -> f32 {
    textures.vertices.floats[corner * FLOATS_PER_CORNER + RECORD_OFFSET]
}

/// The faces drawn by each corner of `textures`.
fn faces_of_each_corner(textures: &DrawingTextures) -> Vec<f32> {
    (0..textures.corner_count)
        .map(|corner| textures.vertices.floats[corner * FLOATS_PER_CORNER + FACES_OFFSET])
        .collect()
}

#[test]
fn a_double_sided_see_through_mesh_is_laid_out_twice_its_faces_turned_away_first() {
    let textures = DrawingTextures::of(&glasses(), EarlierLayout::default());

    // The leaf and the frame, then the lenses and the veil twice each.
    assert_eq!(textures.corner_count, 2 * 3 + 2 * 6);
    let faces = faces_of_each_corner(&textures);
    assert_eq!(faces[..6], [FACES_OF_THE_MESH; 6]);
    assert_eq!(faces[6..9], [FACES_TURNED_AWAY; 3]);
    assert_eq!(faces[9..12], [FACES_TURNED_TOWARD; 3]);
    let mesh_of_corner = |corner: usize| record_of_corner(&textures, corner);
    assert_eq!(
        (6..12).map(mesh_of_corner).collect::<Vec<_>>(),
        [2.0; 6],
        "both of the lenses' layouts name their one record"
    );
}

#[test]
fn a_single_sided_see_through_mesh_is_laid_out_once() {
    let mut drawing = glasses();
    drawing.meshes[0].double_sided = false;

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    assert_eq!(textures.corner_count, 2 * 3 + 3 + 6);
    assert_eq!(
        faces_of_each_corner(&textures)[6..9],
        [FACES_OF_THE_MESH; 3]
    );
}

#[test]
fn each_see_through_mesh_names_its_corners_and_where_it_stands() {
    let mut drawing = glasses();
    drawing.meshes[2].world = Mat4d::translation([0.0, 0.0, -5.0]);

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    assert_eq!(
        textures.see_through,
        [
            SeeThroughCorners {
                first_corner: 6,
                corner_count: 6,
                middle: [0.5, 0.5, 0.0],
            },
            SeeThroughCorners {
                first_corner: 12,
                corner_count: 6,
                middle: [0.5, 0.5, -5.0],
            },
        ]
    );
}

#[test]
fn a_drawing_with_no_see_through_mesh_names_none() {
    let mut drawing = glasses();
    drawing.materials[0].opacity = MaterialInput::Value(1.0);
    drawing.materials[2].opacity = MaterialInput::Value(1.0);

    assert!(
        DrawingTextures::of(&drawing, EarlierLayout::default())
            .see_through
            .is_empty()
    );
}

#[test]
fn a_drawing_whose_see_through_mesh_turns_opaque_lays_its_vertices_out_again() {
    let mut drawing = glasses();
    drawing.geometry_generation = Some(7);
    let before = DrawingTextures::of(&drawing, EarlierLayout::default());
    let again = DrawingTextures::of(&drawing, before.earlier_layout());
    drawing.materials[0].opacity = MaterialInput::Value(1.0);

    let after = DrawingTextures::of(&drawing, again.earlier_layout());

    assert!(Arc::ptr_eq(&before.vertices, &again.vertices));
    assert_ne!(after.vertices.generation, before.vertices.generation);
    assert_eq!(
        after.corner_count,
        before.corner_count - 3,
        "the lenses' corners, laid out once now"
    );
}

#[test]
fn a_material_record_says_whether_its_opacity_fades_all_of_its_light() {
    let mut drawing = glasses();
    drawing.materials[0].opacity_mode = OpacityMode::Presence;
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let record = |material: usize| textures.first_material_texel + material * TEXELS_PER_MATERIAL;
    assert_eq!(texel(&textures.records, record(0))[1], 1.0, "presence");
    assert_eq!(texel(&textures.records, record(1))[1], 0.0, "transparent");
}

#[test]
fn a_material_record_says_whether_a_clear_coat_lies_over_the_surface_and_how_rough_it_is() {
    let mut drawing = glasses();
    drawing.materials[0].specular.clearcoat = MaterialInput::Value(0.5);
    drawing.materials[0].specular.clearcoat_roughness = MaterialInput::Value(0.125);
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let record = |material: usize| textures.first_material_texel + material * TEXELS_PER_MATERIAL;
    assert_eq!(texel(&textures.records, record(0))[2..], [1.0, 0.125]);
    assert_eq!(texel(&textures.records, record(1))[2], 0.0, "no coat");
}

#[test]
fn a_material_record_of_glass_holds_the_alpha_that_cuts_it_away_apart_from_its_opacity() {
    let mut drawing = glasses();
    let glass = |alpha_cutoff: f32| {
        MaterialShading::GltfPbrInMaterialX(Box::new(GltfPbrInputs {
            transmitting: Some(GltfTransmission {
                alpha: MaterialInput::Texture(a_read_of(1, TextureChannel::A)),
                alpha_cutoff,
                thickness: MaterialInput::Value(0.0),
            }),
            specular: MaterialInput::Value(1.0),
            specular_color: MaterialInput::Value([1.0; 3]),
            sheen_color: MaterialInput::Value([0.0; 3]),
            sheen_roughness: MaterialInput::Value(0.0),
            clearcoat_normal: None,
        }))
    };
    drawing.materials[0].shading = glass(0.5);
    drawing.materials[3].shading = glass(0.0);
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let record = |material: usize| textures.first_material_texel + material * TEXELS_PER_MATERIAL;
    let alpha = |material: usize| record(material) + 1 + 7 * TEXELS_PER_MATERIAL_INPUT;

    assert_eq!(texel(&textures.records, record(0))[..2], [0.0, -0.5]);
    assert_eq!(
        texel(&textures.records, alpha(0))[3],
        1.0,
        "read from an image"
    );
    assert_eq!(texel(&textures.records, alpha(0) + 4)[0], 4.0, "its alpha");
    assert_eq!(
        texel(&textures.records, record(3))[1],
        0.0,
        "blended, not cut"
    );
    assert_eq!(texel(&textures.records, alpha(3)), [1.0, 1.0, 1.0, 0.0]);
    let read = &textures.images_read.by_material;
    assert!(
        read[0].contains(&1),
        "a draw binds the image its alpha is read from"
    );
    assert!(!read[3].contains(&1), "and only where that cuts it away");
}
