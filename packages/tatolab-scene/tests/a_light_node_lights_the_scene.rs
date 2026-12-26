// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A light a Light node adds is drawn as the same light in the scene file is, and moves without
//! the scene's meshes being laid out again.

use std::path::Path;

use _native::scene_drawing::{DrawnLight, DrawnLightKind};
use _native::scene_stage::SceneStage;
use _native::scene_stage_layers::AddedLight;

const A_FLOOR_USDA: &str = r#"
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (4, 0, 0), (4, 0, 4), (0, 0, 4)]
    }
"#;

/// A stage in `folder` of a floor and `lights`, as USDA.
fn a_stage(folder: &Path, lights: &str) -> SceneStage {
    let file = folder.join("scene.usda");
    std::fs::write(
        &file,
        format!("#usda 1.0\n\ndef Xform \"World\"\n{{\n{A_FLOOR_USDA}{lights}}}\n"),
    )
    .unwrap();
    SceneStage::open(&file, "", &folder.join("scratch")).unwrap()
}

/// A Transform's numbers that turn nothing and move to `x`, `y`, `z`.
fn moved_to(x: f64, y: f64, z: f64) -> Option<[f64; 16]> {
    Some([
        1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, y, 0.0, 0.0, 1.0, z, 0.0, 0.0, 0.0, 1.0,
    ])
}

fn a_light(kind: &str) -> AddedLight {
    AddedLight {
        name: "Key light".to_owned(),
        kind: kind.to_owned(),
        placement: moved_to(1.0, 3.0, 2.0),
        visible: true,
        color: [1.0, 0.5, 0.25],
        intensity: 8.0,
        width: 2.0,
        height: 0.5,
        angle: 4.0,
        cone_angle: 35.0,
        cone_softness: 0.25,
        casts_shadow: true,
        shadow_softness: 0.5,
        image: None,
    }
}

/// Everything of `light` but the path of its prim.
fn what_it_shines(light: &DrawnLight) -> String {
    let mut light = light.clone();
    light.path = String::new();
    format!("{light:?}")
}

#[test]
fn each_kind_of_added_light_is_drawn_as_the_same_light_in_the_scene_file() {
    let shared = "        color3f inputs:color = (1, 0.5, 0.25)\n        \
                  float inputs:intensity = 8\n        \
                  bool inputs:normalize = 1\n        \
                  float inputs:shadow:softness = 0.5\n        \
                  double3 xformOp:translate = (1, 3, 2)\n        \
                  uniform token[] xformOpOrder = [\"xformOp:translate\"]\n";
    for (kind, schema, own) in [
        ("distant", "DistantLight", "float inputs:angle = 4"),
        ("sphere", "SphereLight", "float inputs:radius = 1"),
        (
            "spot",
            "SphereLight",
            "float inputs:radius = 1\n        float inputs:shaping:cone:angle = 35\n        \
             float inputs:shaping:cone:softness = 0.25",
        ),
        (
            "rect",
            "RectLight",
            "float inputs:width = 2\n        float inputs:height = 0.5",
        ),
        ("disk", "DiskLight", "float inputs:radius = 1"),
        ("dome", "DomeLight", ""),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let in_the_file =
            format!("    def {schema} \"Key\"\n    {{\n{shared}        {own}\n    }}\n");
        let from_the_file = a_stage(folder.path(), &in_the_file).drawing().unwrap();

        let folder = tempfile::tempdir().unwrap();
        let stage = a_stage(folder.path(), "");
        assert!(stage.drawing().unwrap().lights.is_empty());
        stage.replace_added_lights(&[a_light(kind)]).unwrap();
        let added = stage.drawing().unwrap();

        assert_eq!(added.lights.len(), 1, "{kind}");
        assert_eq!(added.lights[0].path, "/AddedLights/Key_light");
        assert_eq!(
            what_it_shines(&added.lights[0]),
            what_it_shines(&from_the_file.lights[0]),
            "{kind}"
        );
    }
}

#[test]
fn an_added_light_moves_switches_off_and_goes_while_the_scenes_own_stay() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(
        folder.path(),
        "    def SphereLight \"Lamp\"\n    {\n    }\n",
    );
    let paths = |stage: &SceneStage| -> Vec<String> {
        let lights = stage.drawing().unwrap().lights;
        lights.into_iter().map(|light| light.path).collect()
    };
    let light = a_light("sphere");
    let another = AddedLight {
        name: "Key-light".to_owned(),
        ..a_light("rect")
    };

    stage
        .replace_added_lights(&[light.clone(), another])
        .unwrap();
    assert_eq!(
        paths(&stage),
        [
            "/World/Lamp",
            "/AddedLights/Key_light",
            "/AddedLights/Key_light_1"
        ]
    );

    let moved = AddedLight {
        placement: moved_to(-5.0, 1.0, 0.0),
        ..light.clone()
    };
    stage.replace_added_lights(&[moved]).unwrap();
    let world = stage.drawing().unwrap().lights[1].world;
    assert_eq!(
        [world[(3, 0)], world[(3, 1)], world[(3, 2)]],
        [-5.0, 1.0, 0.0]
    );

    let off = AddedLight {
        visible: false,
        ..light
    };
    stage.replace_added_lights(&[off]).unwrap();
    assert_eq!(paths(&stage), ["/World/Lamp"]);
    stage.replace_added_lights(&[]).unwrap();
    assert_eq!(paths(&stage), ["/World/Lamp"]);
}

#[test]
fn a_dome_lights_the_scene_from_its_image_and_a_rect_shows_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let image = folder.path().join("sky.png");
    image::RgbaImage::from_pixel(2, 1, image::Rgba([10, 20, 30, 255]))
        .save(&image)
        .unwrap();
    let stage = a_stage(folder.path(), "");
    let shining = |kind| AddedLight {
        image: Some(image.clone()),
        ..a_light(kind)
    };

    stage.replace_added_lights(&[shining("dome")]).unwrap();
    let lit = stage.drawing().unwrap();
    assert!(lit.unreadable_textures.is_empty());
    assert_eq!(lit.environment.unwrap().light, 0);

    stage
        .replace_added_lights(&[shining("rect"), shining("disk")])
        .unwrap();
    let drawn = stage.drawing().unwrap();
    assert!(matches!(drawn.lights[0].kind, DrawnLightKind::Rect { .. }));
    assert!(drawn.lights[0].texture.is_some());
    assert!(drawn.lights[1].texture.is_none(), "a disk shows no image");
}

#[test]
fn a_light_that_cannot_be_added_is_refused_and_the_lights_before_it_stay() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.replace_added_lights(&[a_light("sphere")]).unwrap();

    let nowhere = AddedLight {
        placement: moved_to(f64::NAN, 0.0, 0.0),
        ..a_light("sphere")
    };
    let endless = AddedLight {
        intensity: f32::INFINITY,
        ..a_light("sphere")
    };
    for refused in [a_light("laser"), nowhere, endless] {
        let why = stage.replace_added_lights(&[refused]).unwrap_err();
        assert!(why.to_string().contains("the light Key light"), "{why}");
        assert_eq!(stage.drawing().unwrap().lights.len(), 1);
    }
}
