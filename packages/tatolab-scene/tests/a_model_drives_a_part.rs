// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node down the scene wire, such as a Model whose Part names an object already in the scene,
//! drives that part: places it, hides or shows it, and lets go of it, without adding a new
//! object; a face anchor part's placement is its head transform, as a typed path drove it.

use std::path::{Path, PathBuf};

use _native::scene_drawing::SceneDrawing;
use _native::scene_stage::{PoseEdit, SceneStage, WiredValue};
use _native::scene_stage_layers::DrivenPart;
use openusd::gf;

/// A lamp the scene file places one unit along +X.
const A_ROOM_USDA: &str = r#"#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{
    def Xform "Lamp"
    {
        double3 xformOp:translate = (1, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Mesh "Shade"
        {
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
            point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        }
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

fn origin_under(world: gf::Mat4d) -> [f64; 3] {
    [world[(3, 0)], world[(3, 1)], world[(3, 2)]]
}

fn a_room_in(folder: &Path) -> SceneStage {
    let room = folder.join("room.usda");
    std::fs::write(&room, A_ROOM_USDA).unwrap();
    SceneStage::open(&room, "", &folder.join("scratch")).unwrap()
}

fn the_lamp(placement: Option<[[f64; 4]; 4]>, visible: impl Into<Option<bool>>) -> DrivenPart {
    DrivenPart {
        path: "/World/Lamp".to_owned(),
        placement,
        visible: visible.into(),
        material: None,
    }
}

#[test]
fn a_driven_part_is_placed_hidden_and_let_go_of_without_a_new_object() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_room_in(folder.path());

    stage
        .replace_added(&[], &[the_lamp(Some(moved_by(0.0, 4.0, 0.0)), true)])
        .unwrap();
    let placed = stage.drawing().unwrap();
    assert_eq!(
        placed.meshes.len(),
        1,
        "the part is driven, not added again"
    );
    assert_eq!(placed.meshes[0].path, "/World/Lamp/Shade");
    assert_eq!(origin_under(placed.meshes[0].world), [0.0, 4.0, 0.0]);

    stage.replace_added(&[], &[the_lamp(None, false)]).unwrap();
    assert!(
        stage.drawing().unwrap().meshes.is_empty(),
        "a hidden part is not drawn"
    );

    stage
        .replace_added(&[], &[the_lamp(Some(moved_by(0.0, 6.0, 0.0)), true)])
        .unwrap();
    let shown = stage.drawing().unwrap();
    assert_ne!(
        shown.geometry_generation, placed.geometry_generation,
        "hiding and showing a part lays out what is drawn again"
    );
    stage
        .replace_added(&[], &[the_lamp(Some(moved_by(0.0, 8.0, 0.0)), true)])
        .unwrap();
    let moved = stage.drawing().unwrap();
    assert_eq!(origin_under(moved.meshes[0].world), [0.0, 8.0, 0.0]);
    assert_eq!(
        moved.geometry_generation, shown.geometry_generation,
        "moving a driven part leaves the stage's meshes and their layout as they are"
    );
    stage.replace_added(&[], &[the_lamp(None, true)]).unwrap();
    let kept = stage.drawing().unwrap();
    assert_eq!(
        origin_under(kept.meshes[0].world),
        [1.0, 0.0, 0.0],
        "with no placement the part keeps the file's"
    );

    stage.replace_added(&[], &[]).unwrap();
    assert_eq!(
        origin_under(stage.drawing().unwrap().meshes[0].world),
        [1.0, 0.0, 0.0]
    );
}

#[test]
fn a_part_only_placed_stays_hidden_or_shown_and_keeps_the_layout_as_it_comes_and_goes() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_room_in(folder.path());
    let hide = "#usda 1.0\nover \"World\" { over \"Lamp\" { token visibility = \"invisible\" } }\n";
    let placed = [the_lamp(Some(moved_by(0.0, 4.0, 0.0)), None)];

    let before = stage.drawing().unwrap();
    stage.replace_added(&[], &placed).unwrap();
    let moved = stage.drawing().unwrap();
    assert_eq!(origin_under(moved.meshes[0].world), [0.0, 4.0, 0.0]);
    assert_eq!(moved.geometry_generation, before.geometry_generation);
    stage.replace_added(&[], &[]).unwrap();
    let back = stage.drawing().unwrap();
    assert_eq!(origin_under(back.meshes[0].world), [1.0, 0.0, 0.0]);
    assert_eq!(back.geometry_generation, before.geometry_generation);

    stage.replace_overrides(hide).unwrap();
    stage.replace_added(&[], &placed).unwrap();
    assert!(stage.drawing().unwrap().meshes.is_empty());
}

#[test]
fn a_part_that_is_no_prims_path_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_room_in(folder.path());
    for path in [
        "World/Lamp",
        "/World/La mp",
        "/",
        "/World/Lamp.visibility",
        "/World/Nope",
    ] {
        let refused = stage.replace_added(
            &[],
            &[DrivenPart {
                path: path.to_owned(),
                placement: None,
                visible: Some(true),
                material: None,
            }],
        );
        assert!(
            format!("{refused:?}").contains("NoSuchPrim"),
            "{path}: {refused:?}"
        );
    }
    let mut not_finite = the_lamp(Some(moved_by(0.0, 0.0, 0.0)), true);
    not_finite.placement.as_mut().unwrap()[3][1] = f64::NAN;
    let refused = stage.replace_added(&[], &[not_finite]);
    assert!(format!("{refused:?}").contains("not finite"), "{refused:?}");
    let added = stage.replace_added(
        &[],
        &[DrivenPart {
            path: "/Added/logo".to_owned(),
            placement: None,
            visible: Some(false),
            material: None,
        }],
    );
    assert!(
        format!("{added:?}").contains("node added"),
        "an added object is driven through its own node: {added:?}"
    );
}

#[test]
fn a_driven_part_is_stronger_than_an_edit_and_an_edit_of_its_place_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let room = folder.path().join("room.usda");
    std::fs::write(&room, A_ROOM_USDA).unwrap();
    let edited = r#"#usda 1.0
over "World"
{
    over "Lamp"
    {
        double3 xformOp:translate = (7, 0, 0)
    }
}
"#;
    let stage = SceneStage::open(&room, edited, &folder.path().join("scratch")).unwrap();
    assert_eq!(
        origin_under(stage.drawing().unwrap().meshes[0].world),
        [7.0, 0.0, 0.0]
    );

    stage
        .replace_added(&[], &[the_lamp(Some(moved_by(0.0, 4.0, 0.0)), true)])
        .unwrap();
    assert_eq!(
        origin_under(stage.drawing().unwrap().meshes[0].world),
        [0.0, 4.0, 0.0],
        "the Model's placement beats the edit, as a wire does"
    );
    let moved = PoseEdit {
        translate: Some([2.0, 0.0, 0.0]),
        ..PoseEdit::default()
    };
    let refused = stage.set_pose("/World/Lamp", moved);
    assert!(
        format!("{refused:?}").contains("PoseDrivenByAWire"),
        "{refused:?}"
    );

    stage.replace_added(&[], &[the_lamp(None, false)]).unwrap();
    stage.set_pose("/World/Lamp", moved).unwrap();
}

fn the_face_filter() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/face-filter/scenes/face_filter.usda")
}

/// A head turned a little and a hand's width to the right of half a meter in front of the
/// camera, as a Transform pin carries it.
const A_HEAD: [f64; 16] = [
    0.98, 0.0, 0.199, 8.0, 0.0, 1.0, 0.0, 1.5, -0.199, 0.0, 0.98, -45.0, 0.0, 0.0, 0.0, 1.0,
];

#[test]
fn a_face_anchor_part_placed_by_a_head_transform_draws_the_glasses_where_the_typed_path_did() {
    let folder = tempfile::tempdir().unwrap();
    let typed = SceneStage::open(&the_face_filter(), "", &folder.path().join("typed")).unwrap();
    typed
        .drive(
            "/World/Face",
            "headTransform",
            WiredValue::Transform(A_HEAD),
        )
        .unwrap();
    let part = SceneStage::open(&the_face_filter(), "", &folder.path().join("part")).unwrap();
    let rows: [[f64; 4]; 4] =
        std::array::from_fn(|row| std::array::from_fn(|column| A_HEAD[column * 4 + row]));
    part.replace_added(
        &[],
        &[DrivenPart {
            path: "/World/Face".to_owned(),
            placement: Some(rows),
            visible: Some(true),
            material: None,
        }],
    )
    .unwrap();

    let typed = typed.drawing().unwrap();
    let part = part.drawing().unwrap();
    let glasses: Vec<_> = typed
        .meshes
        .iter()
        .filter(|mesh| mesh.path.starts_with("/World/Face/"))
        .collect();
    assert!(!glasses.is_empty());
    for mesh in glasses {
        let same = part
            .meshes
            .iter()
            .find(|other| other.path == mesh.path)
            .unwrap();
        assert_eq!(same.world, mesh.world, "{}", mesh.path);
    }
    let unseen = SceneStage::open(&the_face_filter(), "", &folder.path().join("unseen"))
        .unwrap()
        .drawing()
        .unwrap();
    let frame = |drawing: &SceneDrawing| {
        drawing
            .meshes
            .iter()
            .find(|mesh| mesh.path.starts_with("/World/Face/"))
            .unwrap()
            .world
    };
    assert_ne!(
        frame(&unseen),
        frame(&part),
        "the head transform moved the glasses"
    );
}

#[test]
fn moving_a_part_with_every_frame_writes_no_file() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_room_in(folder.path());
    let written = || {
        let mut files: Vec<_> = std::fs::read_dir(folder.path().join("scratch"))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let modified = entry.metadata().unwrap().modified().unwrap();
                (entry.path(), std::fs::read(entry.path()).unwrap(), modified)
            })
            .collect();
        files.sort();
        files
    };
    let as_opened = written();
    for frame in 1..4 {
        let height = f64::from(frame);
        stage
            .replace_added(&[], &[the_lamp(Some(moved_by(0.0, height, 0.0)), true)])
            .unwrap();
        let drawn = stage.drawing().unwrap();
        assert_eq!(origin_under(drawn.meshes[0].world), [0.0, height, 0.0]);
    }
    assert_eq!(written(), as_opened);
}
