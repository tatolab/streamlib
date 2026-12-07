// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A character's blend shapes come into the drawing from a glTF mesh's morph targets and from
//! a USD mesh's UsdSkel blend shapes alike: each with the offsets it moves every point by and
//! the weight it is drawn at, which a wire drives through the `blendShape:<name>` attribute of
//! the mesh or a prim above it.

use std::path::Path;

use _native::scene_drawing::{DrawnBlendShapes, SceneDrawing};
use _native::scene_stage::SceneStage;

fn little_endian(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// A .gltf of one triangle whose node `Face` weighs its mesh's two morph targets, `jawOpen`
/// and `mouth smile` as `targetNames` names them, at a quarter and nothing: `jawOpen` moves
/// its first point up one and turns its normal, `mouth smile` moves its third point along X.
fn a_face_gltf(folder: &Path) -> std::path::PathBuf {
    let positions = little_endian(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let jaw_open = little_endian(&[0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    let jaw_open_normals = little_endian(&[0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    let smile = little_endian(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
    let binary = [positions, jaw_open, jaw_open_normals, smile].concat();
    std::fs::write(folder.join("face.bin"), &binary).unwrap();
    let accessor = |view: usize| {
        format!(
            r#"{{"bufferView":{view},"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[2,1,0]}}"#
        )
    };
    let views: Vec<String> = (0..4)
        .map(|view| {
            format!(
                r#"{{"buffer":0,"byteOffset":{},"byteLength":36}}"#,
                view * 36
            )
        })
        .collect();
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"Face","mesh":0,"weights":[0.25,0]}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},
  "targets":[{{"POSITION":1,"NORMAL":2}},{{"POSITION":3}}]}}],
  "extras":{{"targetNames":["jawOpen","mouth smile"]}}}}],
"accessors":[{},{},{},{}],
"bufferViews":[{}],
"buffers":[{{"uri":"face.bin","byteLength":{}}}]}}"#,
        accessor(0),
        accessor(1),
        accessor(2),
        accessor(3),
        views.join(","),
        binary.len()
    );
    let path = folder.join("face.gltf");
    std::fs::write(&path, json).unwrap();
    path
}

/// A USD character: a triangle bound to a skeleton whose animation weighs its one blend shape,
/// `smile`, at three quarters; `smile` moves only its third point, as `pointIndices` names it.
const A_SKINNED_FACE_USDA: &str = r#"#usda 1.0
def SkelRoot "Character"
{
    def Skeleton "Skeleton"
    {
        uniform token[] joints = []
        rel skel:animationSource = </Character/Animation>
    }

    def SkelAnimation "Animation"
    {
        uniform token[] blendShapes = ["frown", "smile"]
        float[] blendShapeWeights = [0.5, 0.75]
    }

    def Mesh "Face"
    {
        rel skel:skeleton = </Character/Skeleton>
        uniform token[] skel:blendShapes = ["smile"]
        rel skel:blendShapeTargets = [</Character/Face/Smile>]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]

        def BlendShape "Smile"
        {
            uniform vector3f[] offsets = [(0, 0, 3)]
            uniform int[] pointIndices = [2]
        }
    }
}
"#;

fn blend_shapes_of<'drawing>(
    drawing: &'drawing SceneDrawing,
    mesh: &str,
) -> &'drawing DrawnBlendShapes {
    drawing
        .meshes
        .iter()
        .find(|drawn| drawn.path == mesh)
        .unwrap_or_else(|| panic!("no mesh {mesh} in {:?}", drawing.meshes))
        .blend_shapes
        .as_ref()
        .expect("the mesh's blend shapes")
}

#[test]
fn a_gltf_meshs_morph_targets_are_its_blend_shapes_weighed_by_its_node() {
    let folder = tempfile::tempdir().unwrap();
    let stage = SceneStage::open(
        &a_face_gltf(folder.path()),
        "",
        &folder.path().join("scratch"),
    )
    .unwrap();

    let drawing = stage.drawing().unwrap();

    let shapes = blend_shapes_of(&drawing, "/Scene/Face/Mesh_0");
    assert_eq!(shapes.names, ["jawOpen", "mouth_smile"]);
    assert_eq!(shapes.point_count, 3);
    assert_eq!(
        *shapes.offsets,
        [
            [0.0, 1.0, 0.0],
            [0.0; 3],
            [0.0; 3],
            [0.0; 3],
            [0.0; 3],
            [2.0, 0.0, 0.0],
        ]
    );
    assert_eq!(shapes.normal_offsets[0], [0.0, 0.5, 0.0]);
    assert_eq!(shapes.normal_offsets[3..], [[0.0; 3]; 3]);
    assert_eq!(shapes.weights, [0.25, 0.0]);
    let mesh = &drawing.meshes[0];
    assert_eq!(*mesh.corner_points, [0, 1, 2]);
}

#[test]
fn a_wire_drives_a_gltf_blend_shapes_weight_on_its_node_and_letting_go_restores_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage = SceneStage::open(
        &a_face_gltf(folder.path()),
        "",
        &folder.path().join("scratch"),
    )
    .unwrap();

    stage
        .drive("/Scene/Face", "blendShape:mouth_smile", 0.5)
        .unwrap();
    let driven = stage.drawing().unwrap();
    stage
        .stop_driving("/Scene/Face", "blendShape:mouth_smile")
        .unwrap();
    let let_go = stage.drawing().unwrap();

    assert_eq!(
        blend_shapes_of(&driven, "/Scene/Face/Mesh_0").weights,
        [0.25, 0.5]
    );
    assert_eq!(
        blend_shapes_of(&let_go, "/Scene/Face/Mesh_0").weights,
        [0.25, 0.0]
    );
}

#[test]
fn a_usd_meshs_blend_shapes_are_weighed_by_its_skeletons_animation_until_a_wire_drives_one() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("character.usda");
    std::fs::write(&source, A_SKINNED_FACE_USDA).unwrap();
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();

    let animated = stage.drawing().unwrap();
    stage
        .drive("/Character", "blendShape:smile", 0.125)
        .unwrap();
    let driven = stage.drawing().unwrap();

    let shapes = blend_shapes_of(&animated, "/Character/Face");
    assert_eq!(shapes.names, ["smile"]);
    assert_eq!(*shapes.offsets, [[0.0; 3], [0.0; 3], [0.0, 0.0, 3.0]]);
    assert_eq!(*shapes.normal_offsets, [[0.0; 3]; 3]);
    assert_eq!(shapes.weights, [0.75]);
    assert_eq!(blend_shapes_of(&driven, "/Character/Face").weights, [0.125]);
}

#[test]
fn a_wire_on_the_animation_drives_the_blend_shape_of_every_mesh_its_skeleton_binds() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("character.usda");
    std::fs::write(&source, A_SKINNED_FACE_USDA).unwrap();
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();

    stage
        .drive("/Character/Animation", "blendShape:smile", 1.0)
        .unwrap();

    assert_eq!(
        blend_shapes_of(&stage.drawing().unwrap(), "/Character/Face").weights,
        [1.0]
    );
}

#[test]
fn a_wired_weight_keeps_the_meshes_geometry_and_a_wire_on_anything_else_reads_it_again() {
    let folder = tempfile::tempdir().unwrap();
    let stage = SceneStage::open(
        &a_face_gltf(folder.path()),
        "",
        &folder.path().join("scratch"),
    )
    .unwrap();
    let at_first = stage.drawing().unwrap();

    stage
        .drive("/Scene/Face", "blendShape:jawOpen", 1.0)
        .unwrap();
    stage
        .drive("/Scene/Face", "xformOp:translate", 2.0)
        .unwrap();
    let weighed = stage.drawing().unwrap();
    stage
        .drive("/Scene/Face/Mesh_0/jawOpen", "offsets", 5.0)
        .unwrap();
    let reshaped = stage.drawing().unwrap();

    assert!(at_first.geometry_generation.is_some());
    assert_eq!(weighed.geometry_generation, at_first.geometry_generation);
    let weighed_shapes = blend_shapes_of(&weighed, "/Scene/Face/Mesh_0");
    assert_eq!(weighed_shapes.weights, [1.0, 0.0]);
    assert!(std::sync::Arc::ptr_eq(
        &weighed_shapes.offsets,
        &blend_shapes_of(&at_first, "/Scene/Face/Mesh_0").offsets
    ));
    assert_ne!(reshaped.geometry_generation, at_first.geometry_generation);
    assert_eq!(
        blend_shapes_of(&reshaped, "/Scene/Face/Mesh_0").offsets[..3],
        [[5.0; 3]; 3]
    );
}
