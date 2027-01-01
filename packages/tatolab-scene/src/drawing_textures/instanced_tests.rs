// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The meshes of an object drawn as many copies, such as an Instances node's shape, are laid out
//! together after the meshes drawn once, each record naming the object, so a draw of their
//! corners draws them alone and every other draw leaves them out.

use super::tests::{a_triangle, texel};
use super::*;
use crate::scene_drawing::{DrawnMaterial, MaterialShading, OpacityMode, SpecularInputs};

/// A floor, two dots' meshes, a lamp and a spark, in that order on the stage, with the dots and
/// the spark each added as an object drawn as copies.
fn a_scene_with_two_instanced_objects() -> SceneDrawing {
    SceneDrawing {
        meshes: vec![
            a_triangle("/World/Floor", None),
            a_triangle("/Added/Dots/Shard/Mesh", None),
            a_triangle("/Added/Sparks/Spark", None),
            a_triangle("/World/Lamp", None),
            a_triangle("/Added/Dots/Shard/Tip", None),
            // A prim named as the dots' prim begins is not under it.
            a_triangle("/Added/DotsTwo", None),
        ],
        instanced: vec!["/Added/Dots".to_owned(), "/Added/Sparks".to_owned()],
        ..SceneDrawing::default()
    }
}

#[test]
fn each_instanced_objects_meshes_are_laid_out_together_after_the_meshes_drawn_once() {
    let textures = DrawingTextures::of(
        &a_scene_with_two_instanced_objects(),
        EarlierLayout::default(),
    );

    assert_eq!(
        *textures.mesh_paths,
        [
            "/World/Floor",
            "/World/Lamp",
            "/Added/DotsTwo",
            "/Added/Dots/Shard/Mesh",
            "/Added/Dots/Shard/Tip",
            "/Added/Sparks/Spark",
        ]
    );
    assert_eq!(
        textures.instanced,
        [
            ("/Added/Dots".to_owned(), 9..15),
            ("/Added/Sparks".to_owned(), 15..18),
        ]
    );
}

#[test]
fn each_mesh_is_named_by_its_path_from_its_first_corner() {
    let drawing = a_scene_with_two_instanced_objects();
    let textures = |drawing: &SceneDrawing| DrawingTextures::of(drawing, EarlierLayout::default());
    let first = textures(&drawing);
    assert_eq!(
        first.grids_named().collect::<Vec<_>>(),
        [
            (0, "/World/Floor"),
            (3, "/World/Lamp"),
            (6, "/Added/DotsTwo"),
            (9, "/Added/Dots/Shard/Mesh"),
            (12, "/Added/Dots/Shard/Tip"),
            (15, "/Added/Sparks/Spark"),
        ]
    );

    let mut renamed = drawing.clone();
    renamed.meshes[0].path = "/World/Ground".to_owned();
    assert!(textures(&drawing).names_its_grids_as(&first));
    assert!(!textures(&renamed).names_its_grids_as(&first));
}

#[test]
fn each_instanced_object_fills_the_box_of_its_own_meshes() {
    let mut drawing = a_scene_with_two_instanced_objects();
    drawing.meshes[4].world = Mat4d::translation([0.0, 5.0, 0.0]);
    drawing.instanced.push("/Added/Empty".to_owned());
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    let [Some(dots), Some(sparks), None] = textures.instanced_boxes()[..] else {
        panic!("the dots and the sparks fill boxes, and nothing the empty one");
    };
    assert_eq!(
        dots.min(),
        sparks.min(),
        "both hold a triangle at the origin"
    );
    assert_eq!(dots.max().y, sparks.max().y + 5.0, "the dots' tip is 5 up");
}

#[test]
fn an_instanced_meshs_record_names_its_object_from_one_and_a_mesh_drawn_once_names_none() {
    let textures = DrawingTextures::of(
        &a_scene_with_two_instanced_objects(),
        EarlierLayout::default(),
    );

    let object_of_mesh = |mesh: usize| texel(&textures.records, mesh * TEXELS_PER_MESH + 10)[3];
    assert_eq!(object_of_mesh(0), 0.0, "the floor is drawn once");
    assert_eq!(
        object_of_mesh(2),
        0.0,
        "the prim beside the dots is drawn once"
    );
    assert_eq!(object_of_mesh(3), 1.0, "the dots' mesh");
    assert_eq!(object_of_mesh(4), 1.0, "the dots' tip");
    assert_eq!(object_of_mesh(5), 2.0, "the spark");
}

#[test]
fn an_instanced_mesh_whose_material_is_partly_transparent_is_never_laid_out_as_see_through() {
    let mut drawing = a_scene_with_two_instanced_objects();
    drawing.materials = vec![DrawnMaterial {
        path: "/World/Looks/Glass".to_owned(),
        base_color: MaterialInput::Value([0.5, 0.5, 0.5]),
        opacity: MaterialInput::Value(0.3),
        opacity_threshold: 0.0,
        opacity_mode: OpacityMode::Transparent,
        metallic: MaterialInput::Value(0.0),
        roughness: MaterialInput::Value(0.5),
        emissive: MaterialInput::Value([0.0; 3]),
        normal: None,
        occlusion: None,
        displacement: None,
        texture_coordinates_primvar: "st".to_owned(),
        second_texture_coordinates_primvar: None,
        specular: SpecularInputs::default(),
        shading: MaterialShading::PreviewSurfaceInMaterialX,
    }];
    drawing.meshes[2].material = Some(0);

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    assert!(textures.see_through.is_empty());
    assert_eq!(textures.instanced[1], ("/Added/Sparks".to_owned(), 15..18));
}

#[test]
fn an_instanced_object_with_no_mesh_has_no_corners() {
    let mut drawing = a_scene_with_two_instanced_objects();
    drawing.instanced.push("/Added/Empty".to_owned());

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    assert_eq!(textures.instanced[2], ("/Added/Empty".to_owned(), 0..0));
}
