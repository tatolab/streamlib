// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A material a Material node hands on is one material however many objects are drawn with it, is
//! drawn in place of theirs, and takes another value without the meshes being laid out again.

use std::path::Path;

use _native::scene_drawing::{DrawnMaterial, MaterialInput, SceneDrawing};
use _native::scene_stage::SceneStage;
use _native::scene_stage_layers::{AddedMaterial, AddedObject, DrivenPart};

const PLAIN_MTLX: &str = r#"<?xml version="1.0"?>
<materialx version="1.39">
  <standard_surface name="plain_surface" type="surfaceshader">
    <input name="specular_roughness" type="float" value="0.25" />
  </standard_surface>
  <surfacematerial name="plain" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="plain_surface" />
  </surfacematerial>
</materialx>
"#;

/// A tile bound, for a preview, to a red Preview Surface of its own.
const A_RED_TILE_USDA: &str = r#"#usda 1.0
(
    defaultPrim = "Tile"
)

def Xform "Tile"
{
    def Mesh "Face"
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0)]
        rel material:binding:preview = </Tile/Looks/Red>
    }

    def Scope "Looks"
    {
        def Material "Red"
        {
            token outputs:surface.connect = </Tile/Looks/Red/Surface.outputs:surface>

            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor = (1, 0, 0)
                float inputs:roughness = 0.75
                token outputs:surface
            }
        }
    }
}
"#;

/// A stage of the red tile, with the plain document beside it in `folder`.
fn a_stage_of_the_tile(folder: &Path) -> SceneStage {
    std::fs::write(folder.join("tile.usda"), A_RED_TILE_USDA).unwrap();
    std::fs::write(folder.join("plain.mtlx"), PLAIN_MTLX).unwrap();
    SceneStage::open(&folder.join("tile.usda"), "", &folder.join("scratch")).unwrap()
}

fn plain(folder: &Path, roughness: Option<f64>) -> AddedMaterial {
    let given = |value| {
        let input = "inputs:plain_surface:specular_roughness".to_owned();
        (String::new(), input, vec![value])
    };
    AddedMaterial {
        name: "Steel look".to_owned(),
        document: folder.join("plain.mtlx"),
        material: "plain".to_owned(),
        values: roughness.map(given).into_iter().collect(),
    }
}

fn a_tile(folder: &Path, name: &str, material: Option<&str>) -> AddedObject {
    AddedObject {
        name: name.to_owned(),
        shape: folder.join("tile.usda"),
        placement: std::array::from_fn(|row| {
            std::array::from_fn(|column| if row == column { 1.0 } else { 0.0 })
        }),
        visible: true,
        instanced: false,
        material: material.map(str::to_owned),
    }
}

/// The material the mesh at `path` is drawn with.
fn drawn_with<'a>(drawing: &'a SceneDrawing, path: &str) -> &'a DrawnMaterial {
    let mesh = drawing.meshes.iter().find(|mesh| mesh.path == path);
    let mesh = mesh.unwrap_or_else(|| panic!("{path} is drawn"));
    &drawing.materials[mesh.material.expect("it is bound")]
}

#[test]
fn objects_and_a_part_share_the_one_material_over_their_own() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let stage = a_stage_of_the_tile(folder);
    let paths = stage
        .replace_added_materials(&[plain(folder, None)])
        .unwrap();
    assert_eq!(paths, ["/AddedMaterials/Steel_look"]);
    let steel = Some(paths[0].as_str());
    let objects = [
        a_tile(folder, "One", steel),
        a_tile(folder, "Two", steel),
        a_tile(folder, "Red", None),
    ];
    let part = DrivenPart {
        path: "/Tile".to_owned(),
        placement: None,
        visible: Some(true),
        material: steel.map(str::to_owned),
    };
    stage
        .replace_added(&objects, std::slice::from_ref(&part))
        .unwrap();

    let drawing = stage.drawing().unwrap();
    for path in ["/Added/One/Face", "/Added/Two/Face", "/Tile/Face"] {
        let materialx = drawn_with(&drawing, path).materialx().expect(path);
        assert!(materialx.document.ends_with("plain.mtlx"), "{path}");
    }
    assert_eq!(
        drawing.materials.len(),
        2,
        "the plain one, and the red tile's own"
    );
    let red = drawn_with(&drawing, "/Added/Red/Face");
    assert_eq!(red.base_color, MaterialInput::Value([1.0, 0.0, 0.0]));

    stage.replace_added(&[], &[]).unwrap();
    stage.replace_added_materials(&[]).unwrap();
    let drawing = stage.drawing().unwrap();
    let own = drawn_with(&drawing, "/Tile/Face");
    assert_eq!(own.base_color, MaterialInput::Value([1.0, 0.0, 0.0]));
}

#[test]
fn another_value_reaches_every_object_and_keeps_the_meshes_laid_out() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let stage = a_stage_of_the_tile(folder);
    let materials = |roughness| {
        let paths = stage.replace_added_materials(&[plain(folder, Some(roughness))]);
        paths.unwrap().remove(0)
    };
    let steel = materials(0.5);
    let objects = ["One", "Two"].map(|name| a_tile(folder, name, Some(&steel)));
    stage.replace_added(&objects, &[]).unwrap();
    let before = stage.drawing().unwrap();

    materials(0.875);
    let after = stage.drawing().unwrap();

    let given = |drawing: &SceneDrawing, path| {
        let materialx = drawn_with(drawing, path).materialx().unwrap();
        materialx.given[0].numbers.clone()
    };
    for path in ["/Added/One/Face", "/Added/Two/Face"] {
        assert_eq!(given(&before, path), [0.5], "{path}");
        assert_eq!(given(&after, path), [0.875], "{path}");
    }
    assert_eq!(before.geometry_generation, after.geometry_generation);
}

#[test]
fn a_material_taken_from_a_scene_file_keeps_its_own_values_under_the_ones_given() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let stage = a_stage_of_the_tile(folder);
    let taken = AddedMaterial {
        name: "Red".to_owned(),
        document: folder.join("tile.usda"),
        material: "/Tile/Looks/Red".to_owned(),
        values: vec![(
            "Surface".to_owned(),
            "inputs:diffuseColor".to_owned(),
            vec![0.0, 0.5, 1.0],
        )],
    };
    let path = stage.replace_added_materials(&[taken]).unwrap().remove(0);
    stage
        .replace_added(&[a_tile(folder, "Blue", Some(&path))], &[])
        .unwrap();

    let drawing = stage.drawing().unwrap();
    let blue = drawn_with(&drawing, "/Added/Blue/Face");
    assert_eq!(blue.base_color, MaterialInput::Value([0.0, 0.5, 1.0]));
    assert_eq!(blue.roughness, MaterialInput::Value(0.75), "the file's own");
    let red = drawn_with(&drawing, "/Tile/Face");
    assert_eq!(red.base_color, MaterialInput::Value([1.0, 0.0, 0.0]));
}

#[test]
fn a_material_that_cannot_be_written_is_refused_and_the_stage_keeps_the_ones_it_had() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let stage = a_stage_of_the_tile(folder);
    let held = stage
        .replace_added_materials(&[plain(folder, None)])
        .unwrap()
        .remove(0);
    let refused = [
        plain(&folder.join("nowhere"), None),
        plain(folder, Some(f64::NAN)),
        AddedMaterial {
            material: "a\"b".to_owned(),
            ..plain(folder, None)
        },
        AddedMaterial {
            values: vec![(String::new(), "inputs:x = 1".to_owned(), vec![1.0])],
            ..plain(folder, None)
        },
        AddedMaterial {
            values: vec![(String::new(), "inputs:a:b".to_owned(), vec![1.0; 5])],
            ..plain(folder, None)
        },
    ];
    for material in refused {
        assert!(
            stage
                .replace_added_materials(std::slice::from_ref(&material))
                .is_err(),
            "{material:?}"
        );
    }
    assert!(stage.materialx_source_of(&held).unwrap().is_some());
}
