// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage takes the objects nodes down the scene wire add: each a prim under
//! `/Added` referencing its file, placed where its node puts it, drawn with the scene's own
//! objects, hidden where its node says, and a scene with no file starting from those alone.

use std::path::Path;

use _native::scene_stage::SceneStage;
use _native::scene_stage_layers::AddedObject;
use openusd::gf;

/// A triangle in a USD file whose default prim is `Shard`.
const A_SHARD_USDA: &str = r#"#usda 1.0
(
    defaultPrim = "Shard"
)

def Xform "Shard"
{
    def Mesh "Mesh"
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
    }
}
"#;

/// A scene of one quad, the file a Scene node opens.
const A_FLOOR_USDA: &str = r#"#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (4, 0, 0), (4, 0, 4), (0, 0, 4)]
    }
}
"#;

fn moved_by(x: f64, y: f64, z: f64) -> [[f64; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [x, y, z, 1.0],
    ]
}

fn a_shard_in(folder: &Path) -> std::path::PathBuf {
    let shard = folder.join("shard.usda");
    std::fs::write(&shard, A_SHARD_USDA).unwrap();
    shard
}

fn origin_under(world: gf::Mat4d) -> [f64; 3] {
    [world[(3, 0)], world[(3, 1)], world[(3, 2)]]
}

#[test]
fn two_added_objects_are_drawn_with_the_scenes_own_each_where_its_node_puts_it() {
    let folder = tempfile::tempdir().unwrap();
    let floor = folder.path().join("floor.usda");
    std::fs::write(&floor, A_FLOOR_USDA).unwrap();
    let shard = a_shard_in(folder.path());
    let stage = SceneStage::open(&floor, "", &folder.path().join("scratch")).unwrap();

    stage
        .replace_added(
            &[
                AddedObject {
                    name: "left shard".to_owned(),
                    shape: shard.clone(),
                    placement: moved_by(-2.0, 0.0, 0.0),
                    visible: true,
                    instanced: false,
                    material: None,
                },
                AddedObject {
                    name: "right shard".to_owned(),
                    shape: shard,
                    placement: moved_by(2.0, 1.0, 0.0),
                    visible: true,
                    instanced: false,
                    material: None,
                },
            ],
            &[],
        )
        .unwrap();
    let drawing = stage.drawing().unwrap();

    let mut paths: Vec<&str> = drawing
        .meshes
        .iter()
        .map(|mesh| mesh.path.as_str())
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            "/Added/left_shard/Mesh",
            "/Added/right_shard/Mesh",
            "/World/Floor"
        ]
    );
    let right = drawing
        .meshes
        .iter()
        .find(|mesh| mesh.path == "/Added/right_shard/Mesh")
        .unwrap();
    assert_eq!(origin_under(right.world), [2.0, 1.0, 0.0]);
}

#[test]
fn a_hidden_object_is_not_drawn_and_replacing_the_added_objects_lets_go_of_the_earlier_ones() {
    let folder = tempfile::tempdir().unwrap();
    let shard = a_shard_in(folder.path());
    let stage = SceneStage::open(Path::new(""), "", &folder.path().join("scratch")).unwrap();

    stage
        .replace_added(
            &[AddedObject {
                name: "shard".to_owned(),
                shape: shard.clone(),
                placement: moved_by(0.0, 0.0, 0.0),
                visible: false,
                instanced: false,
                material: None,
            }],
            &[],
        )
        .unwrap();
    assert!(
        stage.drawing().unwrap().meshes.is_empty(),
        "a hidden object is not drawn"
    );

    stage
        .replace_added(
            &[AddedObject {
                name: "shard".to_owned(),
                shape: shard,
                placement: moved_by(0.0, 3.0, 0.0),
                visible: true,
                instanced: false,
                material: None,
            }],
            &[],
        )
        .unwrap();
    let drawing = stage.drawing().unwrap();
    assert_eq!(
        drawing.meshes.len(),
        1,
        "a scene with no file starts from its added objects"
    );
    assert_eq!(origin_under(drawing.meshes[0].world), [0.0, 3.0, 0.0]);

    stage.replace_added(&[], &[]).unwrap();
    assert!(stage.drawing().unwrap().meshes.is_empty());
}

/// A .gltf of one triangle, its buffer written into it as a `data:` URI.
fn a_triangle_gltf() -> String {
    use base64::Engine as _;
    let positions: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let buffer = base64::engine::general_purpose::STANDARD.encode(&positions);
    format!(
        r#"{{"asset": {{"version": "2.0"}}, "scene": 0, "scenes": [{{"nodes": [0]}}],
  "nodes": [{{"name": "Shard", "mesh": 0}}],
  "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}}}]}}],
  "buffers": [{{"byteLength": 36, "uri": "data:application/octet-project;base64,{buffer}"}}],
  "bufferViews": [{{"buffer": 0, "byteOffset": 0, "byteLength": 36}}],
  "accessors": [{{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]}}]}}"#
    )
}

#[test]
fn a_gltf_object_is_read_into_usd_and_added_as_a_usd_object_is() {
    let folder = tempfile::tempdir().unwrap();
    let gltf = folder.path().join("shard.gltf");
    std::fs::write(&gltf, a_triangle_gltf()).unwrap();
    let stage = SceneStage::open(Path::new(""), "", &folder.path().join("scratch")).unwrap();

    stage
        .replace_added(
            &[AddedObject {
                name: "logo".to_owned(),
                shape: gltf,
                placement: moved_by(1.0, 0.0, 0.0),
                visible: true,
                instanced: false,
                material: None,
            }],
            &[],
        )
        .unwrap();
    let drawing = stage.drawing().unwrap();

    assert_eq!(drawing.meshes.len(), 1, "{:?}", drawing.meshes);
    assert!(
        drawing.meshes[0].path.starts_with("/Added/logo/"),
        "{}",
        drawing.meshes[0].path
    );
    assert_eq!(origin_under(drawing.meshes[0].world), [1.0, 0.0, 0.0]);
}

#[test]
fn a_file_whose_default_prim_is_a_mesh_is_drawn_and_one_with_no_default_prim_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let mesh = folder.path().join("mesh.usda");
    std::fs::write(
        &mesh,
        "#usda 1.0\n(\n    defaultPrim = \"Tri\"\n)\n\ndef Mesh \"Tri\"\n{\n    int[] faceVertexCounts = [3]\n    int[] faceVertexIndices = [0, 1, 2]\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n}\n",
    )
    .unwrap();
    let nameless = folder.path().join("nameless.usda");
    std::fs::write(
        &nameless,
        A_SHARD_USDA.replace("defaultPrim = \"Shard\"", ""),
    )
    .unwrap();
    let stage = SceneStage::open(Path::new(""), "", &folder.path().join("scratch")).unwrap();
    let object = |name: &str, shape: &Path| AddedObject {
        name: name.to_owned(),
        shape: shape.to_owned(),
        placement: moved_by(0.0, 2.0, 0.0),
        visible: true,
        instanced: false,
        material: None,
    };

    stage.replace_added(&[object("tri", &mesh)], &[]).unwrap();
    let drawing = stage.drawing().unwrap();
    assert_eq!(
        drawing.meshes.len(),
        1,
        "the referenced mesh keeps its type"
    );
    assert_eq!(drawing.meshes[0].path, "/Added/tri");
    assert_eq!(origin_under(drawing.meshes[0].world), [0.0, 2.0, 0.0]);

    let refused = stage.replace_added(&[object("nameless", &nameless)], &[]);
    assert!(
        format!("{refused:?}").contains("no default prim"),
        "{refused:?}"
    );
}

#[test]
fn moving_an_added_object_keeps_the_stages_geometry_and_hiding_or_adding_one_changes_it() {
    let folder = tempfile::tempdir().unwrap();
    let shard = a_shard_in(folder.path());
    let stage = SceneStage::open(Path::new(""), "", &folder.path().join("scratch")).unwrap();
    let placed_at = |y: f64, names: &[&str]| -> Vec<AddedObject> {
        names
            .iter()
            .map(|name| AddedObject {
                name: (*name).to_owned(),
                shape: shard.clone(),
                placement: moved_by(0.0, y, 0.0),
                visible: true,
                instanced: false,
                material: None,
            })
            .collect()
    };

    stage
        .replace_added(&placed_at(0.0, &["shard"]), &[])
        .unwrap();
    let first = stage.drawing().unwrap();
    stage
        .replace_added(&placed_at(5.0, &["shard"]), &[])
        .unwrap();
    let moved = stage.drawing().unwrap();
    assert_eq!(
        moved.geometry_generation, first.geometry_generation,
        "a moved object keeps its meshes, so its corners are not read again"
    );
    assert_eq!(origin_under(moved.meshes[0].world), [0.0, 5.0, 0.0]);

    let mut hidden = placed_at(5.0, &["shard"]);
    hidden[0].visible = false;
    stage.replace_added(&hidden, &[]).unwrap();
    let hidden = stage.drawing().unwrap();
    assert_ne!(
        hidden.geometry_generation, first.geometry_generation,
        "hiding an object changes what is drawn, so its blend shapes are laid out again"
    );

    stage
        .replace_added(&placed_at(5.0, &["shard", "another"]), &[])
        .unwrap();
    assert_ne!(
        stage.drawing().unwrap().geometry_generation,
        first.geometry_generation
    );
}

#[test]
fn an_object_added_to_be_drawn_as_copies_names_its_prim_and_lets_go_of_it_once_drawn_once() {
    let folder = tempfile::tempdir().unwrap();
    let floor = folder.path().join("floor.usda");
    std::fs::write(&floor, A_FLOOR_USDA).unwrap();
    let shard = a_shard_in(folder.path());
    let stage = SceneStage::open(&floor, "", &folder.path().join("scratch")).unwrap();
    let dots = |instanced: bool| AddedObject {
        name: "dots".to_owned(),
        shape: shard.clone(),
        placement: moved_by(0.0, 0.0, 0.0),
        visible: true,
        instanced,
        material: None,
    };

    stage.replace_added(&[dots(true)], &[]).unwrap();
    let drawing = stage.drawing().unwrap();
    assert_eq!(drawing.instanced, ["/Added/dots"]);
    assert_eq!(drawing.instanced_object_of("/Added/dots/Mesh"), Some(0));
    assert_eq!(drawing.instanced_object_of("/World/Floor"), None);

    stage.replace_added(&[dots(false)], &[]).unwrap();
    assert!(
        stage.drawing().unwrap().instanced.is_empty(),
        "an object drawn once again is no instanced object"
    );
}

/// A file whose default prim is grown, turned and moved by the operations `order` lists.
fn a_shard_with_a_transform_of_its_own(order: &str) -> String {
    A_SHARD_USDA.replace(
        "def Xform \"Shard\"\n{\n",
        &format!(
            "def Xform \"Shard\"\n{{\n    double3 xformOp:translate = (0, 0, 5)\n    \
             matrix4d xformOp:transform = ((0, 2, 0, 0), (-2, 0, 0, 0), (0, 0, 2, 0), (0, 0, 0, 1))\n    \
             uniform token[] xformOpOrder = [{order}]\n"
        ),
    )
}

#[test]
fn an_added_object_keeps_the_transform_its_file_gives_its_own_root() {
    for order in [
        "\"xformOp:translate\", \"xformOp:transform\"",
        "\"!resetXformStack!\", \"xformOp:translate\", \"xformOp:transform\"",
    ] {
        let folder = tempfile::tempdir().unwrap();
        let shape = folder.path().join("shard.usda");
        std::fs::write(&shape, a_shard_with_a_transform_of_its_own(order)).unwrap();
        let stage = SceneStage::open(Path::new(""), "", &folder.path().join("scratch")).unwrap();
        // Placed a second time, the operations come from what the first reading kept.
        for across in [1.0, 3.0] {
            stage
                .replace_added(
                    &[AddedObject {
                        name: "shard".to_owned(),
                        shape: shape.clone(),
                        placement: moved_by(across, 0.0, 0.0),
                        visible: true,
                        instanced: false,
                        material: None,
                    }],
                    &[],
                )
                .unwrap();
            let world = stage.drawing().unwrap().meshes[0].world;
            assert_eq!(origin_under(world), [across, 0.0, 5.0], "{order}");
            // The corner one along x is turned to y and stands twice as far out.
            let x_axis = [world[(0, 0)], world[(0, 1)], world[(0, 2)]];
            assert_eq!(x_axis, [0.0, 2.0, 0.0], "{order}");
        }
    }
}
