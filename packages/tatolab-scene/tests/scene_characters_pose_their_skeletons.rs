// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A character's skeleton comes into the drawing from a glTF skin and from a UsdSkel
//! `Skeleton` alike: each skinned mesh with the joints that move each of its points and the
//! transform each joint moves them by, which a wire poses through the skeleton's
//! `joint:<path>` attribute.

use std::path::{Path, PathBuf};

use _native::scene_drawing::{DrawnSkin, SceneDrawing};
use _native::scene_stage::{SceneStage, WiredValue};
use openusd::gf::{Mat4d, Vec3d};

fn little_endian(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// A .gltf of a two-joint arm, `Root` at the origin and its child `Tip` one up, and a node
/// `Body` whose triangle is skinned to it: its first point follows `Root`, its second both,
/// and its third `Tip`.
fn an_arm_gltf(folder: &Path) -> PathBuf {
    let positions = little_endian(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let joints: Vec<u8> = vec![0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0];
    let weights = little_endian(&[1.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    #[rustfmt::skip]
    let inverse_binds = little_endian(&[
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 1.0,
    ]);
    let chunks = [positions, joints, weights, inverse_binds];
    let mut views = Vec::new();
    let mut offset = 0;
    for chunk in &chunks {
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{}}}"#,
            chunk.len()
        ));
        offset += chunk.len();
    }
    let binary = chunks.concat();
    std::fs::write(folder.join("arm.bin"), &binary).unwrap();
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0,2]}}],
"nodes":[{{"name":"Root","children":[1]}},{{"name":"Tip","translation":[0,1,0]}},
  {{"name":"Body","mesh":0,"skin":0,"translation":[5,0,0]}}],
"skins":[{{"joints":[0,1],"inverseBindMatrices":3}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2}}}}]}}],
"accessors":[
  {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},
  {{"bufferView":1,"componentType":5121,"count":3,"type":"VEC4"}},
  {{"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"}},
  {{"bufferView":3,"componentType":5126,"count":2,"type":"MAT4"}}],
"bufferViews":[{}],
"buffers":[{{"uri":"arm.bin","byteLength":{}}}]}}"#,
        views.join(","),
        binary.len()
    );
    let path = folder.join("arm.gltf");
    std::fs::write(&path, json).unwrap();
    path
}

/// A USD character standing two along X: a leg of two joints, `Hip` and `Hip/Knee`, bound
/// with the knee one down and resting with it bent a quarter turn about Z, and a triangle
/// moved one along Y that names the knee first in its own joints, its first point weighed by
/// five joints of which the knee weighs most.
const A_LEG_USDA: &str = r#"#usda 1.0
def SkelRoot "Character"
{
    double3 xformOp:translate = (2, 0, 0)
    uniform token[] xformOpOrder = ["xformOp:translate"]

    def Skeleton "Skeleton"
    {
        uniform token[] joints = ["Hip", "Hip/Knee"]
        uniform matrix4d[] bindTransforms = [( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1) ), ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, -1, 0, 1) )]
        uniform matrix4d[] restTransforms = [( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1) ), ( (0, 1, 0, 0), (-1, 0, 0, 0), (0, 0, 1, 0), (0, -1, 0, 1) )]
    }

    def Mesh "Leg"
    {
        double3 xformOp:translate = (0, 1, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
        rel skel:skeleton = </Character/Skeleton>
        uniform token[] skel:joints = ["Hip/Knee", "Hip"]
        int[] primvars:skel:jointIndices = [1, 1, 1, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0] (
            elementSize = 5
            interpolation = "vertex"
        )
        float[] primvars:skel:jointWeights = [0.1, 0.1, 0.1, 0.1, 0.6, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0] (
            elementSize = 5
            interpolation = "vertex"
        )
        point3f[] points = [(0, -1, 0), (0, 0, 0), (1, -1, 0)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
    }
}
"#;

fn skin_of<'drawing>(drawing: &'drawing SceneDrawing, mesh: &str) -> &'drawing DrawnSkin {
    drawing
        .meshes
        .iter()
        .find(|drawn| drawn.path == mesh)
        .unwrap_or_else(|| panic!("no mesh {mesh} in {:?}", drawing.meshes))
        .skin
        .as_ref()
        .expect("the mesh's skin")
}

fn assert_lands_at(transform: &Mat4d, point: [f64; 3], expected: [f64; 3]) {
    let landed = transform.transform(Vec3d::from(point));
    let landed = [landed.x, landed.y, landed.z];
    assert!(
        landed
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-9),
        "{point:?} landed at {landed:?}, not {expected:?}"
    );
}

/// A quarter turn about Z, then a move one up, row by row multiplying a column, as a
/// Transform pin carries it.
const A_QUARTER_TURN_ONE_UP: [f64; 16] = [
    0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

#[test]
fn a_gltf_skin_binds_its_mesh_to_a_skeleton_resting_where_it_was_bound() {
    let folder = tempfile::tempdir().unwrap();
    let stage = SceneStage::open(
        &an_arm_gltf(folder.path()),
        "",
        &folder.path().join("scratch"),
    )
    .unwrap();

    let drawing = stage.drawing().unwrap();

    let skin = skin_of(&drawing, "/Scene/Body/Mesh_0");
    assert_eq!(
        *skin.joint_indices,
        [[0, 0, 0, 0], [0, 1, 0, 0], [1, 0, 0, 0]]
    );
    assert_eq!(
        *skin.joint_weights,
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.5, 0.5, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0]
        ]
    );
    for joint in &skin.joint_transforms {
        assert!(joint.is_close(Mat4d::IDENTITY, 1e-9), "{joint:?}");
    }
    // The skin, not the node that holds it, places the mesh.
    assert_eq!(drawing.meshes[0].world, Mat4d::IDENTITY);
    assert_eq!(
        stage.joint_poses_of("/Scene/Skeleton_0").unwrap()[1].0,
        "joint:Root:Tip"
    );
}

#[test]
fn a_wire_poses_a_gltf_joint_and_its_mesh_follows_until_it_lets_go() {
    let folder = tempfile::tempdir().unwrap();
    let stage = SceneStage::open(
        &an_arm_gltf(folder.path()),
        "",
        &folder.path().join("scratch"),
    )
    .unwrap();

    stage
        .drive(
            "/Scene/Skeleton_0",
            "joint:Root:Tip",
            WiredValue::Transform(A_QUARTER_TURN_ONE_UP),
        )
        .unwrap();
    let posed = stage.drawing().unwrap();
    stage
        .stop_driving("/Scene/Skeleton_0", "joint:Root:Tip")
        .unwrap();
    let let_go = stage.drawing().unwrap();

    let tip = &skin_of(&posed, "/Scene/Body/Mesh_0").joint_transforms[1];
    // A point one above the tip turns a quarter about it.
    assert_lands_at(tip, [0.0, 2.0, 0.0], [-1.0, 1.0, 0.0]);
    assert!(
        skin_of(&posed, "/Scene/Body/Mesh_0").joint_transforms[0].is_close(Mat4d::IDENTITY, 1e-9)
    );
    assert!(
        skin_of(&let_go, "/Scene/Body/Mesh_0").joint_transforms[1].is_close(Mat4d::IDENTITY, 1e-9)
    );
}

#[test]
fn a_usd_skeleton_poses_its_mesh_in_its_own_space_by_the_mesh_s_own_joint_order() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("leg.usda");
    std::fs::write(&source, A_LEG_USDA).unwrap();
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();

    let drawing = stage.drawing().unwrap();

    let skin = skin_of(&drawing, "/Character/Leg");
    // The four joints that weigh the first point most, scaled to sum to one.
    assert_eq!(skin.joint_indices[0][0], 0);
    let total: f32 = skin.joint_weights[0].iter().sum();
    assert!((total - 1.0).abs() < 1e-6);
    assert!((skin.joint_weights[0][0] - 0.6 / 0.9).abs() < 1e-6);
    assert_eq!(skin.joint_indices[1], [1, 0, 0, 0]);
    assert_eq!(skin.joint_indices[2], [0, 0, 0, 0]);
    // The mesh's joint 0 is the knee, bound one down and resting bent a quarter turn.
    let knee = &skin.joint_transforms[0];
    assert_lands_at(knee, [1.0, -1.0, 0.0], [0.0, 0.0, 0.0]);
    assert!(skin.joint_transforms[1].is_close(Mat4d::IDENTITY, 1e-9));
    // It lands in its skeleton's space, which stands two along X.
    assert_lands_at(&drawing.meshes[0].world, [0.0; 3], [2.0, 0.0, 0.0]);
}

#[test]
fn a_wire_poses_a_usd_joint_over_its_rest_transform() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("leg.usda");
    std::fs::write(&source, A_LEG_USDA).unwrap();
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();
    #[rustfmt::skip]
    let straight_one_down = [
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, -1.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ];

    stage
        .drive(
            "/Character/Skeleton",
            "joint:Hip:Knee",
            WiredValue::Transform(straight_one_down),
        )
        .unwrap();

    let drawing = stage.drawing().unwrap();
    assert!(
        skin_of(&drawing, "/Character/Leg").joint_transforms[0].is_close(Mat4d::IDENTITY, 1e-9)
    );
    let poses = stage.joint_poses_of("/Character/Skeleton").unwrap();
    assert_eq!(poses[1], ("joint:Hip:Knee".to_owned(), straight_one_down));
}
