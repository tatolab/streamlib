// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage moves what is under a face anchor with the head transform a wire drives
//! it with, under the stage's camera, holds a head occluder just behind the head's centre and, with
//! face points wired, behind the face's own surface, and hands on a camera background for Scene
//! Render to draw behind everything.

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

    stage
        .drive("/World/Face", "headTransform", head.clone())
        .unwrap();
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

/// The tangent of half the stage camera's view across and up: USD's default 20.955 and
/// 15.2908 apertures over its 50 focal length.
const HALF_WIDTH: f64 = 20.955 / 100.0;
const HALF_HEIGHT: f64 = 15.2908 / 100.0;

/// The corners of the default ellipsoid a head occluder is made of: 16 rings by 24 segments,
/// six corners each.
const ELLIPSOID_CORNERS: usize = 16 * 24 * 6;

/// How far the head's centre is from the camera before a face is seen, in centimetres: half a
/// metre to the canonical face's origin and 2.5 cm on, behind it.
const HEAD_CENTRE_DEPTH: f64 = 52.5;

/// Face points as Face landmarks writes them, around the middle of the frame: a ring of 32 as
/// wide as a face half a metre away, 6 cm nearer the camera than the head's centre, and its
/// middle, the nose, 2 cm nearer still, each depth in frame widths.
fn face_points_round_the_middle() -> Vec<[f64; 3]> {
    let frame_width = 2.0 * HALF_WIDTH * HEAD_CENTRE_DEPTH;
    let ring_depth = 6.0 / frame_width;
    let mut points: Vec<[f64; 3]> = (0..32)
        .map(|step| {
            let around = std::f64::consts::TAU * f64::from(step) / 32.0;
            [
                0.5 + 0.07 * around.cos(),
                0.5 + 0.1 * around.sin(),
                -ring_depth,
            ]
        })
        .collect();
    points.push([0.5, 0.5, -ring_depth - 2.0 / frame_width]);
    points
}

#[test]
fn wired_face_points_add_the_faces_surface_to_its_head_occluder_where_the_camera_sees_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(folder.path());
    let points = face_points_round_the_middle();

    stage
        .drive(
            "/World/Face",
            "facePoints",
            WiredValue::Points(points.clone()),
        )
        .unwrap();
    let drawing = stage.drawing().unwrap();

    let [head] = drawing.occluders.as_slice() else {
        panic!("one occluder: {:?}", drawing.occluders.len());
    };
    let face = &head.positions[ELLIPSOID_CORNERS..];
    assert!(
        face.len() > 300,
        "the face's surface: {} corners",
        face.len()
    );
    let mut nearest = f64::INFINITY;
    let mut deepest = f64::NEG_INFINITY;
    for position in face {
        // Seen from the camera, 1 along X and 2 up, looking down -Z.
        let seen = head
            .world
            .transform(gf::Vec3d::from(position.map(f64::from)))
            - gf::Vec3d::from([1.0, 2.0, 0.0]);
        let depth = -seen.z * 100.0;
        let across = 0.5 + seen.x / -seen.z / HALF_WIDTH / 2.0;
        let down = 0.5 - seen.y / -seen.z / HALF_HEIGHT / 2.0;
        assert!(
            (0.43 - 1e-6..=0.57 + 1e-6).contains(&across)
                && (0.4 - 1e-6..=0.6 + 1e-6).contains(&down),
            "{position:?} is seen at ({across}, {down}), off the face"
        );
        nearest = nearest.min(depth);
        deepest = deepest.max(depth);
    }
    // Each set back 3 mm behind the skin.
    assert!(
        (nearest - (HEAD_CENTRE_DEPTH - 8.0 + 0.3)).abs() < 0.2,
        "the nose: {nearest}"
    );
    assert!(
        deepest <= HEAD_CENTRE_DEPTH - 6.0 + 0.3 + 1e-6,
        "the ring: {deepest}"
    );
    assert_eq!(head.normals.len(), head.positions.len());
}

#[test]
fn a_head_occluder_is_the_ellipsoid_alone_without_face_points_and_points_refuse_another_type() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(folder.path());

    let drawing = stage.drawing().unwrap();
    assert_eq!(drawing.occluders[0].positions.len(), ELLIPSOID_CORNERS);

    let refusal = stage
        .drive(
            "/World/Face",
            "attachment",
            WiredValue::Points(face_points_round_the_middle()),
        )
        .unwrap_err();
    assert!(
        matches!(refusal, SceneRefusal::NotDrivenByPoints { .. }),
        "{refusal}"
    );
}
