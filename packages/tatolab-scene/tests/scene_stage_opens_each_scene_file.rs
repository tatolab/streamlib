// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage opens a .usda, a .usdz and a .glb, keeps edits in its override layer
//! across a reopen without writing the scene file, and refuses a broken or missing file.

use std::path::{Path, PathBuf};

use _native::scene_refusal::SceneRefusal;
use _native::scene_stage::{PoseEdit, ScenePrim, SceneStage};

const A_ROOM_USDA: &str = r#"#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{
    def Xform "Chair"
    {
        double3 xformOp:translate = (1, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Cube "Seat"
        {
        }
    }

    def Xform "Lamp"
    {
    }
}
"#;

fn prim(path: &str, type_name: &str) -> ScenePrim {
    ScenePrim {
        path: path.to_owned(),
        type_name: type_name.to_owned(),
    }
}

fn the_room_prims() -> Vec<ScenePrim> {
    vec![
        prim("/World", "Xform"),
        prim("/World/Chair", "Xform"),
        prim("/World/Chair/Seat", "Cube"),
        prim("/World/Lamp", "Xform"),
    ]
}

fn written(folder: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = folder.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn a_room_usdz(folder: &Path) -> PathBuf {
    let path = folder.join("room.usdz");
    let mut archive = openusd::usdz::ArchiveWriter::create(&path).unwrap();
    archive
        .add_layer("room.usda", A_ROOM_USDA.as_bytes())
        .unwrap();
    archive.finish().unwrap();
    path
}

/// A GLB of one node, "Box Node", holding one triangle in a red material, moved by 2 along y.
fn a_one_triangle_glb() -> Vec<u8> {
    let positions: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let binary: Vec<u8> = positions
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"Box Node","mesh":0,"translation":[0,2,0]}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],
"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0,0,1]}}}}],
"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],
"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{length}}}],
"buffers":[{{"byteLength":{length}}}]}}"#,
        length = binary.len()
    );
    let mut json = json.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + binary.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json);
    glb.extend_from_slice(&(binary.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&binary);
    glb
}

#[test]
fn a_usda_opens_with_every_prim_in_order() {
    let folder = tempfile::tempdir().unwrap();
    let room = written(folder.path(), "room.usda", A_ROOM_USDA.as_bytes());

    let stage = SceneStage::open(&room, "", &folder.path().join("scratch")).unwrap();

    assert_eq!(stage.prims().unwrap(), the_room_prims());
    assert_eq!(
        stage
            .pose_of("/World/Chair")
            .unwrap()
            .map(|pose| pose.translate),
        Some([1.0, 0.0, 0.0])
    );
}

#[test]
fn a_usdz_opens_as_the_layer_it_packages() {
    let folder = tempfile::tempdir().unwrap();
    let room = a_room_usdz(folder.path());

    let stage = SceneStage::open(&room, "", &folder.path().join("scratch")).unwrap();

    assert_eq!(stage.prims().unwrap(), the_room_prims());
}

#[test]
fn a_glb_opens_as_xforms_and_meshes_under_the_scene_prim() {
    let folder = tempfile::tempdir().unwrap();
    let glb = written(folder.path(), "box.glb", &a_one_triangle_glb());

    let stage = SceneStage::open(&glb, "", &folder.path().join("scratch")).unwrap();

    assert_eq!(
        stage.prims().unwrap(),
        vec![
            prim("/Scene", "Xform"),
            prim("/Scene/Box_Node", "Xform"),
            prim("/Scene/Box_Node/Mesh_0", "Mesh"),
            prim("/Scene/Materials", "Scope"),
            prim("/Scene/Materials/Material_0", "Material"),
            prim("/Scene/Materials/Material_0/PreviewSurface", "Shader"),
        ]
    );
}

#[test]
fn an_edit_survives_a_reopen_from_the_override_layer_and_leaves_the_file_as_it_was() {
    let folder = tempfile::tempdir().unwrap();
    let room = written(folder.path(), "room.usda", A_ROOM_USDA.as_bytes());
    let stage = SceneStage::open(&room, "", &folder.path().join("scratch")).unwrap();

    stage
        .set_pose(
            "/World/Chair",
            PoseEdit {
                translate: Some([4.0, 5.0, 6.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap();
    stage
        .set_pose(
            "/World/Lamp",
            PoseEdit {
                translate: Some([0.0, 3.0, 0.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap();
    let overrides = stage.overrides_usda().unwrap();
    drop(stage);
    let reopened =
        SceneStage::open(&room, &overrides, &folder.path().join("scratch again")).unwrap();

    assert_eq!(
        reopened
            .pose_of("/World/Chair")
            .unwrap()
            .map(|pose| pose.translate),
        Some([4.0, 5.0, 6.0])
    );
    assert_eq!(
        reopened
            .pose_of("/World/Lamp")
            .unwrap()
            .map(|pose| pose.translate),
        Some([0.0, 3.0, 0.0])
    );
    assert_eq!(std::fs::read_to_string(&room).unwrap(), A_ROOM_USDA);
    assert!(overrides.contains("over \"Chair\""), "{overrides}");
    assert!(
        !overrides.contains("Seat"),
        "the override layer holds only edits: {overrides}"
    );
}

#[test]
fn a_translate_authored_on_a_glb_prim_survives_a_reopen() {
    let folder = tempfile::tempdir().unwrap();
    let glb = written(folder.path(), "box.glb", &a_one_triangle_glb());
    let stage = SceneStage::open(&glb, "", &folder.path().join("scratch")).unwrap();

    stage
        .set_pose(
            "/Scene/Box_Node",
            PoseEdit {
                translate: Some([0.0, 0.0, -2.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap();
    let overrides = stage.overrides_usda().unwrap();
    let reopened =
        SceneStage::open(&glb, &overrides, &folder.path().join("scratch again")).unwrap();

    assert_eq!(
        reopened
            .pose_of("/Scene/Box_Node")
            .unwrap()
            .map(|pose| pose.translate),
        Some([0.0, 0.0, -2.0])
    );
    assert_eq!(std::fs::read(&glb).unwrap(), a_one_triangle_glb());
}

#[test]
fn a_missing_file_is_refused_naming_it() {
    let folder = tempfile::tempdir().unwrap();
    let refusal = SceneStage::open(&folder.path().join("gone.usdz"), "", folder.path())
        .err()
        .unwrap();

    assert!(matches!(refusal, SceneRefusal::Missing { .. }), "{refusal}");
    assert!(refusal.to_string().contains("gone.usdz"), "{refusal}");
}

#[test]
fn a_broken_file_is_refused_with_the_parsers_reason() {
    let folder = tempfile::tempdir().unwrap();
    let broken_usda = written(
        folder.path(),
        "broken.usda",
        b"#usda 1.0\ndef Xform \"World\" {",
    );
    let broken_glb = written(folder.path(), "broken.glb", b"glTF not really");

    for broken in [broken_usda, broken_glb] {
        let refusal = SceneStage::open(&broken, "", &folder.path().join("scratch"))
            .err()
            .unwrap();
        assert!(
            matches!(refusal, SceneRefusal::Unreadable { .. }),
            "{refusal}"
        );
    }
}

#[test]
fn a_file_that_is_no_scene_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let picture = written(folder.path(), "photo.png", b"not a scene");

    let refusal = SceneStage::open(&picture, "", folder.path()).err().unwrap();

    assert!(
        matches!(refusal, SceneRefusal::NotASceneFile { .. }),
        "{refusal}"
    );
}

#[test]
fn an_edit_of_a_prim_the_scene_lacks_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let room = written(folder.path(), "room.usda", A_ROOM_USDA.as_bytes());
    let stage = SceneStage::open(&room, "", &folder.path().join("scratch")).unwrap();

    let refusal = stage
        .set_pose(
            "/World/Sofa",
            PoseEdit {
                translate: Some([0.0, 0.0, 0.0]),
                ..PoseEdit::default()
            },
        )
        .err()
        .unwrap();

    assert!(
        matches!(refusal, SceneRefusal::NoSuchPrim { .. }),
        "{refusal}"
    );
}

#[test]
fn a_broken_override_layer_is_refused_as_the_override_layer_and_not_the_file() {
    let folder = tempfile::tempdir().unwrap();
    let room = written(folder.path(), "room.usda", A_ROOM_USDA.as_bytes());

    let refusal = SceneStage::open(
        &room,
        "#usda 1.0\nover \"World\" {",
        &folder.path().join("scratch"),
    )
    .err()
    .unwrap();

    assert!(
        matches!(refusal, SceneRefusal::OverridesUnreadable { .. }),
        "{refusal}"
    );
    let reason = refusal.to_string();
    assert!(
        !reason.contains("scratch"),
        "the reason names no scratch folder: {reason}"
    );
    assert!(reason.contains("overrides.usda:"), "{reason}");
}

#[test]
fn a_float_translate_is_read_as_well_as_a_double_one() {
    let folder = tempfile::tempdir().unwrap();
    let lamp = written(
        folder.path(),
        "lamp.usda",
        b"#usda 1.0\ndef Xform \"Lamp\"\n{\n    float3 xformOp:translate = (0.5, 2, -1)\n    uniform token[] xformOpOrder = [\"xformOp:translate\"]\n}\n",
    );

    let stage = SceneStage::open(&lamp, "", &folder.path().join("scratch")).unwrap();

    assert_eq!(
        stage.pose_of("/Lamp").unwrap().map(|pose| pose.translate),
        Some([0.5, 2.0, -1.0])
    );
}

#[test]
fn a_gltf_whose_node_hierarchy_loops_is_refused_rather_than_recursing_forever() {
    let folder = tempfile::tempdir().unwrap();
    let looping = written(
        folder.path(),
        "loop.gltf",
        br#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"name":"A","children":[1]},{"name":"B","children":[0]}]}"#,
    );

    let refusal = SceneStage::open(&looping, "", &folder.path().join("scratch"))
        .err()
        .unwrap();

    assert!(
        matches!(refusal, SceneRefusal::Unreadable { .. }),
        "{refusal}"
    );
}

#[test]
fn a_prim_whose_translate_is_a_float_one_is_moved_and_survives_a_reopen() {
    let folder = tempfile::tempdir().unwrap();
    let lamp = written(
        folder.path(),
        "lamp.usda",
        b"#usda 1.0\ndef Xform \"Lamp\"\n{\n    float3 xformOp:translate = (0.5, 2, -1)\n    uniform token[] xformOpOrder = [\"xformOp:translate\"]\n}\n",
    );
    let stage = SceneStage::open(&lamp, "", &folder.path().join("scratch")).unwrap();

    stage
        .set_pose(
            "/Lamp",
            PoseEdit {
                translate: Some([4.0, 5.0, 6.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap();
    let overrides = stage.overrides_usda().unwrap();
    let reopened =
        SceneStage::open(&lamp, &overrides, &folder.path().join("scratch again")).unwrap();

    assert_eq!(
        stage.pose_of("/Lamp").unwrap().map(|pose| pose.translate),
        Some([4.0, 5.0, 6.0])
    );
    assert_eq!(
        reopened
            .pose_of("/Lamp")
            .unwrap()
            .map(|pose| pose.translate),
        Some([4.0, 5.0, 6.0])
    );
}

/// An override layer holding edits of a glTF scene's prims, which a USD scene lacks.
const EDITS_OF_ANOTHER_SCENE: &str = r#"#usda 1.0

over "Scene"
{
    over "node_helmet"
    {
        double3 xformOp:translate = (0, 2, 0)
    }
}

over "World"
{
    over "Chair"
    {
        double3 xformOp:translate = (5, 0, 0)
    }

    over "Sofa"
    {
        double3 xformOp:translate = (1, 1, 1)
    }
}
"#;

#[test]
fn edits_of_prims_the_scene_lacks_are_kept_apart_and_the_rest_apply() {
    let folder = tempfile::tempdir().unwrap();
    let room = written(folder.path(), "room.usda", A_ROOM_USDA.as_bytes());

    let stage = SceneStage::open(
        &room,
        EDITS_OF_ANOTHER_SCENE,
        &folder.path().join("scratch"),
    )
    .unwrap();

    assert_eq!(
        stage.prims().unwrap(),
        the_room_prims(),
        "a prim only an edit names is no prim of the scene"
    );
    assert_eq!(
        stage.overridden_prims_the_scene_lacks().unwrap(),
        vec!["/World/Sofa".to_owned(), "/Scene".to_owned()],
        "each prim the scene lacks is named once, from the topmost, in the stage's order"
    );
    assert_eq!(
        stage.pose_of("/World/Chair").unwrap().unwrap().translate,
        [5.0, 0.0, 0.0],
        "an edit of a prim the scene has applies"
    );
    assert!(
        stage.overrides_usda().unwrap().contains("node_helmet"),
        "the edits it lacks prims for stay in the layer, for a scene that has them"
    );
    stage
        .drawing()
        .expect("the scene draws with them in the layer");
}

#[test]
fn a_scene_with_every_prim_its_edits_name_lacks_none() {
    let folder = tempfile::tempdir().unwrap();
    let room = written(folder.path(), "room.usda", A_ROOM_USDA.as_bytes());

    let stage = SceneStage::open(&room, "", &folder.path().join("scratch")).unwrap();
    stage
        .set_pose(
            "/World/Lamp",
            PoseEdit {
                translate: Some([0.0, 3.0, 0.0]),
                ..PoseEdit::default()
            },
        )
        .unwrap();

    assert_eq!(
        stage.overridden_prims_the_scene_lacks().unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn an_over_the_scene_file_itself_holds_is_no_prim_and_no_edit_it_lacks() {
    let folder = tempfile::tempdir().unwrap();
    let room = written(
        folder.path(),
        "room.usda",
        format!("{A_ROOM_USDA}\nover \"Extra\"\n{{\n    over \"Thing\"\n    {{\n    }}\n}}\n")
            .as_bytes(),
    );

    let stage = SceneStage::open(&room, "", &folder.path().join("scratch")).unwrap();

    assert_eq!(stage.prims().unwrap(), the_room_prims());
    assert_eq!(
        stage.overridden_prims_the_scene_lacks().unwrap(),
        Vec::<String>::new(),
        "only an edit in the override layer is one"
    );
}
