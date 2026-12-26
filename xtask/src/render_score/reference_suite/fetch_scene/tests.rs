// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::Write as _;

use super::*;
use crate::render_score::reference_suite::SceneCredit;

fn scene_wrapped_as(wrap: SceneWrap) -> (SuiteScene, SceneWrap) {
    let scene = SuiteScene {
        name: "chess".to_owned(),
        kind: "close product shot".to_owned(),
        credit: SceneCredit {
            title: "A Beautiful Game".to_owned(),
            notice: "© 2020, ASWF".to_owned(),
            source: "https://example.org/chess".to_owned(),
            license: "CC BY 4.0".to_owned(),
            license_url: None,
        },
        scene: None,
        fetch: Vec::new(),
        wrap: Some(wrap.clone()),
        shots: vec![
            SuiteShot {
                name: "board".to_owned(),
                translate: [0.62, 0.42, 0.62],
                rotate_xyz_degrees: [-23.98, 45.0, 0.0],
                focal_length_mm: None,
            },
            SuiteShot {
                name: "kings".to_owned(),
                translate: [0.05, 0.1, 0.5],
                rotate_xyz_degrees: [-2.79, 13.13, 0.0],
                focal_length_mm: Some(37.79),
            },
        ],
        references: "scripts/reference_suite/chess.json".to_owned(),
    };
    (scene, wrap)
}

fn z_up_wrap() -> SceneWrap {
    SceneWrap {
        entry: "scene/scene.usda".to_owned(),
        prim: Some("/root".to_owned()),
        up_axis: "Z".to_owned(),
        meters_per_unit: 1.0,
        hidden: Vec::new(),
        environment: Some(WrapEnvironment {
            texture: "examples/virtual-set/scenes/textures/studio_small_09_2k.hdr".to_owned(),
            intensity: 1.0,
            in_scene: false,
        }),
        camera: WrapCamera {
            focal_length: 35.31,
            horizontal_aperture: 36.0,
            vertical_aperture: 20.25,
            clipping_range: [0.01, 100.0],
        },
    }
}

#[test]
fn a_z_up_scene_is_turned_into_the_wrappers_y_up_frame_beside_its_dome_and_camera() {
    let (scene, wrap) = scene_wrapped_as(z_up_wrap());

    let layer = wrapper_layer(&scene, &wrap).unwrap();

    for expected in [
        "defaultPrim = \"Set\"",
        "upAxis = \"Y\"",
        "metersPerUnit = 1",
        "prepend references = @./scene/scene.usda@</root>",
        "float3 xformOp:rotateXYZ = (-90.0, 0, 0)",
        "float3 xformOp:scale = (1.0, 1.0, 1.0)",
        "def DomeLight \"Environment\"",
        "asset inputs:texture:file = @./studio_small_09_2k.hdr@",
        "def Camera \"Shot\"",
        "float focalLength = 35.31",
        "float2 clippingRange = (0.01, 100.0)",
        "double3 xformOp:translate = (0.62, 0.42, 0.62)",
        "float3 xformOp:rotateXYZ = (-23.98, 45.0, 0.0)",
        "A Beautiful Game for Tatolab's reference suite",
    ] {
        assert!(
            layer.contains(expected),
            "{expected:?} is missing from\n{layer}"
        );
    }
}

#[test]
fn a_y_up_scene_in_centimeters_is_scaled_to_meters_and_not_turned() {
    let (scene, wrap) = scene_wrapped_as(SceneWrap {
        prim: None,
        up_axis: "Y".to_owned(),
        meters_per_unit: 0.01,
        environment: None,
        hidden: vec!["cameras".to_owned()],
        ..z_up_wrap()
    });

    let layer = wrapper_layer(&scene, &wrap).unwrap();

    assert!(
        layer.contains("prepend references = @./scene/scene.usda@\n"),
        "{layer}"
    );
    assert!(
        layer.contains("float3 xformOp:rotateXYZ = (0.0, 0, 0)"),
        "{layer}"
    );
    assert!(
        layer.contains(
            "        over \"cameras\"\n        {\n            token visibility = \"invisible\"\n        }\n    }\n"
        ),
        "{layer}"
    );
    assert!(
        layer.contains("float3 xformOp:scale = (0.01, 0.01, 0.01)"),
        "{layer}"
    );
    assert!(!layer.contains("DomeLight"), "{layer}");
}

#[test]
fn a_scene_with_another_up_axis_or_no_shot_is_refused() {
    let (scene, wrap) = scene_wrapped_as(SceneWrap {
        up_axis: "X".to_owned(),
        ..z_up_wrap()
    });
    assert!(wrapper_layer(&scene, &wrap).is_err());

    let (mut scene, wrap) = scene_wrapped_as(z_up_wrap());
    scene.shots.clear();
    assert!(wrapper_layer(&scene, &wrap).is_err());
}

#[test]
fn a_repository_archives_leading_directory_is_stripped_when_asked() {
    assert_eq!(
        member_path(Path::new("ALab-2.3.0/entry.usda"), true),
        Some(PathBuf::from("entry.usda"))
    );
    assert_eq!(member_path(Path::new("ALab-2.3.0/"), true), None);
    assert_eq!(
        member_path(Path::new("scene.usda"), false),
        Some(PathBuf::from("scene.usda"))
    );
}

#[test]
fn a_later_archive_unpacks_over_an_earlier_ones_files() {
    let scratch = tempfile::tempdir().unwrap();
    let write_zip = |name: &str, members: &[(&str, &str)]| {
        let path = scratch.path().join(name);
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (member, text) in members {
            writer
                .start_file(*member, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(text.as_bytes()).unwrap();
        }
        writer.finish().unwrap();
        path
    };
    let archive = |strip_leading_directory| FetchedArchive {
        url: String::new(),
        sha256: String::new(),
        parts: Vec::new(),
        into: String::new(),
        strip_leading_directory,
    };
    let base = write_zip(
        "base.zip",
        &[
            ("ALab-2.3.0/geo/desk.usda", "placeholder"),
            ("ALab-2.3.0/entry.usda", "entry"),
        ],
    );
    let techvars = write_zip("techvars.zip", &[("geo/desk.usda", "the real desk")]);
    let into = scratch.path().join("alab");

    unpack(&base, &archive(true), &into).unwrap();
    unpack(&techvars, &archive(false), &into).unwrap();

    assert_eq!(
        std::fs::read_to_string(into.join("entry.usda")).unwrap(),
        "entry"
    );
    assert_eq!(
        std::fs::read_to_string(into.join("geo/desk.usda")).unwrap(),
        "the real desk"
    );
}

#[test]
fn a_change_to_where_an_archive_unpacks_or_its_stripping_changes_the_unpacked_record() {
    let archive = |into: &str, strip_leading_directory| FetchedArchive {
        url: String::new(),
        sha256: "8e0c2e57".to_owned(),
        parts: Vec::new(),
        into: into.to_owned(),
        strip_leading_directory,
    };
    let record = unpacked_record(&[archive("", false)]);
    assert_eq!(record, unpacked_record(&[archive("", false)]));
    assert_ne!(record, unpacked_record(&[archive("", true)]));
    assert_ne!(record, unpacked_record(&[archive("ALab", false)]));
}
