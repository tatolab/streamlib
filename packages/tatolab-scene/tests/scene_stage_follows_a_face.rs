// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage moves what is under a face anchor with the head transform a wire drives
//! it with, under the stage's camera, holds a head occluder just behind the head's centre, and hands on
//! a camera background for Scene Render to draw behind everything.

use std::path::Path;

use _native::scene_refusal::SceneRefusal;
use _native::scene_stage::{DrivenValue, SceneStage, WiredValue};
use openusd::gf;

/// A stage in metres, its camera 1 along X and 2 up, holding glasses under a face anchor on the
/// nose bridge, a head occluder under the same anchor, and a camera background.
const A_FACE_FILTER_USDA: &str = r#"#usda 1.0
(
    metersPerUnit = 1
    upAxis = "Y"
)

def Xform "World"
{
    def Camera "Shot"
    {
        double3 xformOp:translate = (1, 2, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def CameraBackground "Video"
    {
    }

    def FaceAnchor "Face"
    {
        uniform token attachment = "noseBridge"
        double3 xformOp:translate = (100, 100, 100)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Mesh "Glasses"
        {
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
            point3f[] points = [(-0.07, 0, 0), (0.07, 0, 0), (0, 0.02, 0)]
        }

        def HeadOccluder "Head"
        {
        }
    }
}
"#;

fn opened(folder: &Path) -> SceneStage {
    let path = folder.join("face.usda");
    std::fs::write(&path, A_FACE_FILTER_USDA).unwrap();
    SceneStage::open(&path, "", &folder.join("scratch")).unwrap()
}

fn origin_of(stage: &SceneStage, prim: &str) -> [f64; 3] {
    let origin = stage
        .world_transform_of(prim)
        .unwrap()
        .transform(gf::Vec3d::from([0.0; 3]));
    [origin.x, origin.y, origin.z]
}

fn assert_near(actual: [f64; 3], expected: [f64; 3]) {
    for axis in 0..3 {
        assert!(
            (actual[axis] - expected[axis]).abs() < 1e-9,
            "{actual:?} is not {expected:?}"
        );
    }
}

/// A head transform, as Face landmarks writes one: a turn of `degrees` about the head's up
/// axis, then moved to `centimetres` in front of the camera, multiplying a column row by row.
fn a_head_transform(degrees: f64, centimetres: [f64; 3]) -> WiredValue {
    let (sin, cos) = degrees.to_radians().sin_cos();
    WiredValue::Transform([
        cos,
        0.0,
        sin,
        centimetres[0],
        0.0,
        1.0,
        0.0,
        centimetres[1],
        -sin,
        0.0,
        cos,
        centimetres[2],
        0.0,
        0.0,
        0.0,
        1.0,
    ])
}

/// The nose bridge of MediaPipe's canonical face, in centimetres.
const NOSE_BRIDGE: [f64; 3] = [0.0, 3.271027, 5.236015];

#[test]
fn before_a_face_is_seen_the_anchor_is_half_a_metre_in_front_of_the_camera() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(folder.path());

    assert_near(
        origin_of(&stage, "/World/Face/Glasses"),
        [
            1.0,
            2.0 + NOSE_BRIDGE[1] / 100.0,
            -0.5 + NOSE_BRIDGE[2] / 100.0,
        ],
    );
}

#[test]
fn what_is_under_a_face_anchor_moves_with_the_head_as_the_stage_camera_sees_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(folder.path());

    stage
        .drive(
            "/World/Face",
            "headTransform",
            a_head_transform(90.0, [10.0, 0.0, -40.0]),
        )
        .unwrap();

    // Turned a quarter about its up axis, the nose bridge's forward 5.2 cm points along +X.
    assert_near(
        origin_of(&stage, "/World/Face/Glasses"),
        [
            1.0 + (10.0 + NOSE_BRIDGE[2]) / 100.0,
            2.0 + NOSE_BRIDGE[1] / 100.0,
            -0.4,
        ],
    );
    // A point under the anchor is in the stage's units, turned with the head.
    let world = stage.world_transform_of("/World/Face/Glasses").unwrap();
    let side = world.transform(gf::Vec3d::from([0.07, 0.0, 0.0]))
        - world.transform(gf::Vec3d::from([0.0; 3]));
    assert_near([side.x, side.y, side.z], [0.0, 0.0, -0.07]);
}

#[test]
fn a_wired_transform_is_read_back_as_it_was_driven_and_refused_by_an_attribute_of_another_type() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(folder.path());
    let head = a_head_transform(30.0, [1.0, 2.0, -45.0]);

    stage.drive("/World/Face", "headTransform", head).unwrap();
    let WiredValue::Transform(numbers) = head else {
        unreachable!()
    };
    assert_eq!(
        stage
            .driven_value_of("/World/Face", "headTransform")
            .unwrap(),
        Some(DrivenValue::Transform(numbers))
    );

    let refusal = stage.drive("/World/Face", "attachment", head).unwrap_err();
    assert!(
        matches!(refusal, SceneRefusal::NotDrivenByATransform { .. }),
        "{refusal}"
    );
    assert!(refusal.to_string().contains("is a token"), "{refusal}");
}

#[test]
fn a_head_occluder_under_an_anchor_sits_behind_the_heads_centre_wherever_the_anchor_is_attached() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(folder.path());

    let drawing = stage.drawing().unwrap();

    let [head] = drawing.occluders.as_slice() else {
        panic!("one occluder: {:?}", drawing.occluders.len());
    };
    let count = head.positions.len() as f64;
    let centre: [f64; 3] = std::array::from_fn(|axis| {
        head.positions
            .iter()
            .map(|position| f64::from(position[axis]))
            .sum::<f64>()
            / count
    });
    let in_world = head.world.transform(gf::Vec3d::from(centre));
    // Behind the head's centre, 0.7 cm up and 3.5 cm back in the canonical face, half a metre
    // ahead.
    assert!((in_world.x - 1.0).abs() < 1e-3, "{in_world:?}");
    assert!((in_world.y - (2.0 + 0.007)).abs() < 2e-3, "{in_world:?}");
    assert!((in_world.z - (-0.5 - 0.035)).abs() < 1e-3, "{in_world:?}");
    let widest = head
        .positions
        .iter()
        .map(|position| f64::from(position[0]))
        .fold(f64::MIN, f64::max);
    assert!(
        (widest - 0.076).abs() < 1e-6,
        "7.6 cm to the side: {widest}"
    );
    assert!(
        drawing
            .meshes
            .iter()
            .all(|mesh| mesh.path != "/World/Face/Head"),
        "an occluder is no mesh"
    );
}

#[test]
fn a_camera_background_is_handed_on_by_its_path() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(folder.path());

    let drawing = stage.drawing().unwrap();

    let paths: Vec<&str> = drawing
        .backgrounds
        .iter()
        .map(|background| background.path.as_str())
        .collect();
    assert_eq!(paths, ["/World/Video"]);
}

#[test]
fn a_head_occluder_under_an_anchor_hands_on_its_live_face_where_the_head_is() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(folder.path());
    stage
        .drive(
            "/World/Face",
            "headTransform",
            a_head_transform(30.0, [1.0, 2.0, -45.0]),
        )
        .unwrap();

    let drawing = stage.drawing().unwrap();

    let [face] = drawing.faces.as_slice() else {
        panic!("one face: {:?}", drawing.faces.len());
    };
    assert_eq!(face.path, "/World/Face/Head");
    // The middle of the face's points, 4.159 cm forward in the canonical face, turned 30 degrees
    // about Y: 4.159 cos 30 nearer than the 45 cm the head transform moves it ahead.
    let expected_depth = 45.0 - 4.159 * 30f64.to_radians().cos();
    assert!(
        (face.points_depth - expected_depth).abs() < 1e-9,
        "{}",
        face.points_depth
    );
    // The face looks along its +Z, turned 30 degrees about Y, and its front plane is 4 cm ahead
    // of the head's middle that way.
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let [x, y, z, offset] = face.front_plane;
    assert!((x - sin).abs() < 1e-9 && y.abs() < 1e-9 && (z - cos).abs() < 1e-9);
    let plane_point = [1.0 + 4.0 * sin, 2.0, -45.0 + 4.0 * cos];
    let expected_offset = x * plane_point[0] + y * plane_point[1] + z * plane_point[2];
    assert!((offset - expected_offset).abs() < 1e-9, "{offset}");
    // Half a metre ahead of the camera, which stands 1 along X and 2 up in a stage in metres.
    let ahead = face.world.transform(gf::Vec3d::from([0.0, 0.0, -50.0]));
    assert!(
        (ahead - gf::Vec3d::from([1.0, 2.0, -0.5])).length() < 1e-9,
        "{ahead:?}"
    );
}
