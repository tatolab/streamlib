// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An override layer that only moves prims places them before the stage takes it in, where a stage
//! opened with that layer has them, and whatever is read or changed of the stage after has it.

use std::path::Path;

use _native::scene_stage::{PoseEdit, SceneStage};
use _native::scene_stage_layers::{AddedCamera, AddedObject};

const A_BENCH_WITH_A_CUP_USDA: &str = r#"#usda 1.0
(
    defaultPrim = "World"
)
def Xform "World"
{
    def Xform "Bench"
    {
        double3 xformOp:translate = (1, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Scope "Looks"
        {
            def Material "Wood"
            {
            }
        }

        def Mesh "Cup"
        {
            point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
            int[] faceVertexCounts = [4]
            int[] faceVertexIndices = [0, 1, 2, 3]
        }

        def Mesh "Saucer"
        {
            token visibility = "invisible"
            point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0)]
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
        }
    }

    def SphereLight "Lamp"
    {
    }
}
"#;

const BENCH: &str = "/World/Bench";
const CUP: &str = "/World/Bench/Cup";
const LAMP: &str = "/World/Lamp";

fn a_stage(folder: &Path, overrides: &str) -> SceneStage {
    let path = folder.join("bench.usda");
    std::fs::write(&path, A_BENCH_WITH_A_CUP_USDA).unwrap();
    SceneStage::open(&path, overrides, &folder.join("scratch")).unwrap()
}

/// An override layer saying `bench` of the bench, `cup` of the cup on it and `lamp` of the lamp.
fn saying(bench: &str, cup: &str, lamp: &str) -> String {
    format!(
        "#usda 1.0\nover \"World\"\n{{\n    over \"Bench\"\n    {{\n        {bench}\n        \
         over \"Cup\"\n        {{\n            {cup}\n        }}\n    }}\n    \
         over \"Lamp\"\n    {{\n        {lamp}\n    }}\n}}\n"
    )
}

fn at(x: u8) -> String {
    format!("double3 xformOp:translate = ({x}, 0, 0)")
}

fn placed_at(x: u8) -> String {
    format!(
        "{}\n uniform token[] xformOpOrder = [\"xformOp:translate\"]",
        at(x)
    )
}

const TURNED: &str = "float3 xformOp:rotateXYZ = (0, 90, 0)\n \
     uniform token[] xformOpOrder = [\"xformOp:rotateXYZ\", \"xformOp:translate\"]";

/// Whether `stage` has the bench, the cup and the lamp where one opened with `overrides` does, as
/// it places each `moved` names and as a gizmo is drawn on each.
fn stands_as_opened_with(overrides: &str, stage: &SceneStage, moved: &[(String, String)]) {
    let folder = tempfile::tempdir().unwrap();
    stands_as_opened(&a_stage(folder.path(), overrides), stage, moved, overrides);
}

fn stands_as_opened(
    opened: &SceneStage,
    stage: &SceneStage,
    moved: &[(String, String)],
    when: &str,
) {
    if !moved.is_empty() {
        let worlds = |stage: &SceneStage| stage.prims_moved(moved).unwrap().unwrap().worlds;
        let now = worlds(stage);
        for (path, world) in &worlds(opened) {
            assert_eq!(now.get(path), Some(world), "{path}: {when}");
        }
    }
    for path in [BENCH, CUP, LAMP] {
        assert_eq!(
            stage.pivot_and_axes_of(path).unwrap(),
            opened.pivot_and_axes_of(path).unwrap(),
            "{path}: {when}"
        );
    }
}

#[test]
fn prims_an_override_layer_moves_stand_where_a_stage_opened_with_it_has_them() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.drawing().unwrap();
    for overrides in [
        saying(&at(2), "", ""),
        saying(&at(3), "", ""),
        // The cup's first place, while the bench it is on waits for the stage too.
        saying(&at(3), &placed_at(4), ""),
        saying(&at(3), &placed_at(4), &placed_at(7)),
        saying(TURNED, &placed_at(4), &placed_at(7)),
        // The bench let go of, which goes back to where its file has it.
        saying("", &placed_at(5), ""),
        saying(
            "uniform token[] xformOpOrder = [\"!resetXformStack!\"]",
            "",
            "",
        ),
        String::new(),
    ] {
        let moved = (stage.prims_alone_moved_by_overrides(&overrides))
            .unwrap()
            .unwrap();

        assert!(stage.move_by_overrides(&overrides).unwrap(), "{overrides}");

        assert!(!moved.is_empty(), "{overrides}");
        stands_as_opened_with(&overrides, &stage, &moved);
    }
}

#[test]
fn what_is_read_or_changed_after_a_move_has_it() {
    let moved = saying(&at(2), &placed_at(4), "");
    let moved_stage = |folder: &Path| {
        let stage = a_stage(folder, "");
        stage.drawing().unwrap();
        assert!(stage.move_by_overrides(&moved).unwrap());
        stage
    };
    type Change = fn(&SceneStage);
    let changes: [(&str, Change); 6] = [
        ("nothing", |_| ()),
        ("its text read", |stage| {
            assert!(stage.overrides_usda().unwrap().contains("(4, 0, 0)"));
        }),
        ("drawn whole", |stage| {
            stage.drawing().unwrap();
        }),
        ("a wire driving what it moved", |stage| {
            stage.drive(CUP, "xformOp:translate", 9.0).unwrap();
        }),
        ("a wire driving another prim", |stage| {
            stage.drive(LAMP, "inputs:intensity", 9.0).unwrap();
        }),
        ("an edit of what it moved", |stage| {
            let edit = PoseEdit {
                translate: Some([6.0, 0.0, 0.0]),
                ..PoseEdit::default()
            };
            stage.set_pose(BENCH, edit).unwrap();
        }),
    ];
    for (name, change) in changes {
        let (folder, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let stage = moved_stage(folder.path());
        let opened = a_stage(other.path(), &moved);

        change(&stage);
        change(&opened);

        // Every pivot first, as reading a world has the stage take in what waits.
        stands_as_opened(&opened, &stage, &[], name);
        for path in [BENCH, CUP, LAMP] {
            let world = |stage: &SceneStage| stage.world_transform_of(path).unwrap();
            assert_eq!(world(&stage), world(&opened), "{path} after {name}");
        }
    }
}

#[test]
fn an_override_layer_the_stage_itself_must_take_in_changes_nothing_until_it_does() {
    let folder = tempfile::tempdir().unwrap();
    let held = saying(&at(2), "", "");
    let stage = a_stage(folder.path(), &held);
    stage.drive(LAMP, "xformOp:translate", 5.0).unwrap();
    for overrides in [
        // The place its file has is under the one the stage holds.
        String::new(),
        // A wire drives the lamp's place.
        saying(&at(2), "", &at(3)),
        saying(&at(2), "", "half3 xformOp:scale = (1, 2, 1)"),
        // Of another type than the file's, which the stage reads over this one.
        saying("float3 xformOp:translate = (3, 0, 0)", "", ""),
        saying(&at(2), "color3f[] primvars:displayColor = [(1, 0, 0)]", ""),
        saying(&at(2), "over \"Spoon\" {\n}", "{"),
    ] {
        assert!(!stage.move_by_overrides(&overrides).unwrap(), "{overrides}");
        assert_eq!(
            stage.pivot_and_axes_of(BENCH).unwrap().unwrap().pivot.x,
            2.0,
            "{overrides}"
        );
    }
}

const HIDDEN: &str = "token visibility = \"invisible\"";
const SHOWN: &str = "token visibility = \"inherited\"";

/// Follow `overrides` as Scene Render does, and say which meshes it hides in place; `None` where the
/// stage is drawn whole for it.
fn hidden_in_place_by(stage: &SceneStage, overrides: &str) -> Option<Vec<String>> {
    let changed = stage.prims_alone_moved_by_overrides(overrides).unwrap()?;
    if !stage.move_by_overrides(overrides).unwrap() {
        stage.replace_overrides(overrides).unwrap();
    }
    let hidden = stage.prims_moved(&changed).unwrap()?.hidden;
    let mut hidden: Vec<_> = (hidden.into_iter())
        .filter_map(|(path, is_hidden)| is_hidden.then_some(path))
        .collect();
    hidden.sort_unstable();
    Some(hidden)
}

fn meshes_drawn(stage: &SceneStage) -> Vec<String> {
    let drawing = stage.drawing().unwrap();
    drawing.meshes.into_iter().map(|mesh| mesh.path).collect()
}

#[test]
fn what_an_override_layer_hides_is_hidden_before_the_stage_takes_it_in_and_after() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    assert_eq!(meshes_drawn(&stage), [CUP]);
    for (overrides, hidden) in [
        (saying(HIDDEN, "", ""), true),
        // Shown itself, and hidden by the bench it is on.
        (saying(HIDDEN, SHOWN, ""), true),
        (saying(SHOWN, HIDDEN, ""), true),
        // The bench moves as the cup on it stays hidden.
        (saying(&at(3), HIDDEN, ""), true),
        (saying(&at(3), SHOWN, ""), false),
        (saying("", HIDDEN, ""), true),
        (String::new(), false),
    ] {
        let now = hidden_in_place_by(&stage, &overrides);

        let expected = if hidden { vec![CUP.to_owned()] } else { vec![] };
        assert_eq!(now, Some(expected), "{overrides}");
        let other = tempfile::tempdir().unwrap();
        let opened = a_stage(other.path(), &overrides);
        assert_eq!(meshes_drawn(&opened).is_empty(), hidden, "{overrides}");
    }

    hidden_in_place_by(&stage, &saying("", HIDDEN, ""));
    assert!(meshes_drawn(&stage).is_empty(), "the stage takes it in");
}

#[test]
fn a_prim_no_drawing_holds_to_show_or_hide_has_the_stage_drawn_whole() {
    let hidden = saying("", HIDDEN, "");
    let saucer = |said: &str| saying(&format!("over \"Saucer\" {{\n{said}\n}}"), "", "");
    for (held, overrides) in [
        // Hidden since before the last drawing, by an edit and by the file.
        (hidden.as_str(), saying("", SHOWN, "")),
        (&hidden, String::new()),
        ("", saucer(SHOWN)),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let stage = a_stage(folder.path(), held);
        stage.drawing().unwrap();

        assert_eq!(hidden_in_place_by(&stage, &overrides), None, "{overrides}");

        let other = tempfile::tempdir().unwrap();
        let opened = a_stage(other.path(), &overrides);
        assert_eq!(meshes_drawn(&stage), meshes_drawn(&opened), "{overrides}");
    }
}

#[test]
fn a_light_an_override_layer_hides_is_hidden_in_place_and_a_camera_is_not() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.drawing().unwrap();
    let hidden = hidden_in_place_by(&stage, &saying("", "", HIDDEN));
    assert_eq!(hidden, Some(vec![LAMP.to_owned()]));

    let camera = "#usda 1.0\ndef Camera \"Shot\" {\n}\ndef Xform \"World\" {\n}\n";
    std::fs::write(folder.path().join("shot.usda"), camera).unwrap();
    let scratch = folder.path().join("other");
    let stage = SceneStage::open(&folder.path().join("shot.usda"), "", &scratch).unwrap();
    stage.drawing().unwrap();
    let hiding = format!("#usda 1.0\nover \"Shot\" {{\n{HIDDEN}\n}}\n");
    assert_eq!(hidden_in_place_by(&stage, &hiding), None);
}

#[test]
fn a_mesh_hidden_in_place_then_drawn_without_is_shown_by_a_whole_drawing() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.drawing().unwrap();
    assert!(hidden_in_place_by(&stage, &saying("", HIDDEN, "")).is_some());
    assert!(meshes_drawn(&stage).is_empty());

    assert_eq!(hidden_in_place_by(&stage, &saying("", SHOWN, "")), None);
    assert_eq!(meshes_drawn(&stage), [CUP]);
}

#[test]
fn a_mesh_an_edit_shows_moves_with_what_holds_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.drawing().unwrap();
    let shown = |bench: &str| {
        let saucer = "over \"Saucer\" {\n token visibility = \"inherited\"\n}";
        saying(&format!("{bench}\n{saucer}"), "", "")
    };
    stage.replace_overrides(&shown(&at(2))).unwrap();
    let moved = [(BENCH.to_owned(), "xformOp:translate".to_owned())];

    assert!(stage.move_by_overrides(&shown(&at(3))).unwrap());

    let worlds = stage.prims_moved(&moved).unwrap().unwrap().worlds;
    assert!(worlds.contains_key("/World/Bench/Saucer"));
}

#[test]
fn a_prim_inside_an_instance_an_override_layer_says_nothing_of_to_the_stage_stays() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("chair.usda"),
        "#usda 1.0\n(\n defaultPrim = \"Chair\"\n)\ndef Xform \"Chair\"\n{\n def Xform \"Leg\"\n {\n }\n}\n",
    )
    .unwrap();
    let scene = folder.path().join("scene.usda");
    std::fs::write(
        &scene,
        "#usda 1.0\ndef \"World\"\n{\n def \"Bench\" (\n instanceable = true\n \
         references = @./chair.usda@\n )\n {\n }\n}\n",
    )
    .unwrap();
    let stage = SceneStage::open(&scene, "", &folder.path().join("scratch")).unwrap();
    let leg = format!("over \"Leg\" {{\n{}\n}}", placed_at(9));

    assert!(!stage.move_by_overrides(&saying(&leg, "", "")).unwrap());
    // The instance itself moves.
    assert!(
        stage
            .move_by_overrides(&of_the_bench(&placed_at(9)))
            .unwrap()
    );
    let leg = stage.pivot_and_axes_of("/World/Bench/Leg").unwrap();
    assert_eq!(leg.unwrap().pivot.x, 9.0);
}

/// An override layer saying `bench` of the bench alone.
fn of_the_bench(bench: &str) -> String {
    format!("#usda 1.0\nover \"World\"\n{{\n over \"Bench\"\n {{\n {bench}\n }}\n}}\n")
}

#[test]
fn what_a_face_anchor_holds_stands_where_the_camera_an_override_layer_moves_sees_it() {
    const A_FACE: &str = r#"#usda 1.0
def Xform "World"
{
    def Camera "Shot"
    {
        double3 xformOp:translate = (1, 2, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def FaceAnchor "Face"
    {
        uniform token attachment = "noseBridge"

        def Mesh "Glasses"
        {
            point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0)]
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
        }
    }
}
"#;
    let moved = of_the_bench(&at(9)).replace("Bench", "Shot");
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("face.usda");
    std::fs::write(&path, A_FACE).unwrap();
    let stage = |overrides: &str, scratch: &str| {
        SceneStage::open(&path, overrides, &folder.path().join(scratch)).unwrap()
    };
    let opened = stage(&moved, "opened");
    let glasses = "/World/Face/Glasses";
    type Read = fn(&SceneStage, &str) -> String;
    let reads: [Read; 2] = [
        |stage, path| format!("{:?}", stage.pivot_and_axes_of(path).unwrap()),
        |stage, path| format!("{:?}", stage.world_transform_of_at(path, 0.0).unwrap()),
    ];
    for (index, read) in reads.iter().enumerate() {
        let following = stage("", &format!("following{index}"));
        assert!(following.move_by_overrides(&moved).unwrap());
        assert_eq!(read(&following, glasses), read(&opened, glasses));
    }
}

#[test]
fn a_mesh_and_a_camera_nodes_add_move_with_what_moves_them() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.drawing().unwrap();
    let names = |paths: &[&str]| -> Vec<String> {
        let moved: Vec<_> = (paths.iter())
            .map(|path| ((*path).to_owned(), "xformOp:translate".to_owned()))
            .collect();
        let worlds = stage.prims_moved(&moved).unwrap().unwrap().worlds;
        worlds.into_keys().collect()
    };
    let camera = |name: &str| AddedCamera {
        name: name.to_owned(),
        placement: None,
        field_of_view: 40.0,
    };
    let first = stage.replace_added_cameras(&[camera("One")]).unwrap();
    assert_eq!(names(&["/AddedCameras"]), first);
    let other = stage.replace_added_cameras(&[camera("Two")]).unwrap();
    assert_eq!(names(&["/AddedCameras"]), other);

    let object = AddedObject {
        name: "Spare".to_owned(),
        shape: folder.path().join("bench.usda"),
        placement: std::array::from_fn(|row| {
            std::array::from_fn(|at| f64::from(u8::from(row == at)))
        }),
        visible: true,
        instanced: false,
        material: None,
    };
    stage.replace_added(&[object], &[]).unwrap();
    assert!(
        (names(&["/Added"]).iter()).any(|path| path.ends_with("/Cup")),
        "the added bench's cup"
    );
}

const LAMP_TURNED_UP: &str = "float inputs:intensity = 4\ncolor3f inputs:color = (1, 0, 0)";

/// How the lamp of `stage` shines, and whether it is hidden, as a change of `attribute` has it.
fn lamp_shining_by(stage: &SceneStage, attribute: &str) -> String {
    let moved = stage.prims_moved(&[(LAMP.to_owned(), attribute.to_owned())]);
    let shining = moved.unwrap().expect("the lamp shines in place").shining;
    let lamp = &shining[LAMP];
    format!("{:?}, hidden: {}", lamp.light, lamp.is_hidden)
}

#[test]
fn a_light_an_override_layer_has_shine_otherwise_shines_as_on_a_stage_opened_with_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.drawing().unwrap();
    let scaled = "float3 xformOp:scale = (2, 2, 2)\nfloat inputs:radius = 3\n\
                  uniform token[] xformOpOrder = [\"xformOp:scale\"]";
    for lamp in [
        LAMP_TURNED_UP.to_owned(),
        format!("{LAMP_TURNED_UP}\n{}", placed_at(3)),
        format!("double inputs:intensity = 2\n{HIDDEN}"),
        scaled.to_owned(),
        "bool inputs:normalize = 1\nbool inputs:shadow:enable = 0".to_owned(),
        String::new(),
    ] {
        let overrides = saying("", HIDDEN, &lamp);

        assert!(stage.move_by_overrides(&overrides).unwrap(), "{lamp}");

        let other = tempfile::tempdir().unwrap();
        let opened = a_stage(other.path(), &overrides);
        assert_eq!(
            lamp_shining_by(&stage, "inputs:intensity"),
            lamp_shining_by(&opened, "inputs:intensity"),
            "{lamp}"
        );
    }
}

#[test]
fn a_mesh_is_shown_in_place_after_a_light_changed_while_it_was_hidden() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.drawing().unwrap();
    assert!(hidden_in_place_by(&stage, &saying("", HIDDEN, "")).is_some());

    assert!(
        stage
            .move_by_overrides(&saying("", HIDDEN, LAMP_TURNED_UP))
            .unwrap()
    );
    lamp_shining_by(&stage, "inputs:intensity");

    assert!(hidden_in_place_by(&stage, &saying("", SHOWN, LAMP_TURNED_UP)).is_some());
    assert_eq!(meshes_drawn(&stage), [CUP]);
    let lamp = &stage.drawing().unwrap().lights[0];
    assert_eq!(lamp.color, [1.0, 0.0, 0.0]);
}

#[test]
fn a_light_that_shines_otherwise_is_moved_by_what_holds_it_in_place() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.drawing().unwrap();
    assert!(
        stage
            .move_by_overrides(&saying("", "", LAMP_TURNED_UP))
            .unwrap()
    );

    let overrides = saying(&at(2), "", LAMP_TURNED_UP);
    assert!(stage.move_by_overrides(&overrides).unwrap());

    let moved = [(BENCH.to_owned(), "xformOp:translate".to_owned())];
    stands_as_opened_with(&overrides, &stage, &moved);
}

#[test]
fn a_wire_goes_over_how_an_override_layer_has_a_light_shine() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.drawing().unwrap();
    assert!(
        stage
            .move_by_overrides(&saying("", "", LAMP_TURNED_UP))
            .unwrap()
    );
    stage.drive(LAMP, "inputs:intensity", 9.0).unwrap();
    let wired = lamp_shining_by(&stage, "inputs:intensity");

    let dimmed = saying("", HIDDEN, "float inputs:intensity = 1");
    assert!(!stage.move_by_overrides(&dimmed).unwrap());
    assert!(
        stage
            .move_by_overrides(&saying("", HIDDEN, LAMP_TURNED_UP))
            .unwrap()
    );
    assert_eq!(lamp_shining_by(&stage, "inputs:intensity"), wired);
}

#[test]
fn what_only_a_stage_can_say_of_a_light_is_left_to_it() {
    let folder = tempfile::tempdir().unwrap();
    let scene = folder.path().join("lights.usda");
    std::fs::write(
        &scene,
        "#usda 1.0\ndef DomeLight \"Sky\" {\n}\n\
         def SphereLight \"Flicker\" {\n float inputs:intensity.timeSamples = { 0: 1, 24: 2 }\n}\n\
         def SphereLight \"Lamp\" {\n float inputs:intensity = 1\n}\n\
         def Shader \"Paint\" {\n color3f inputs:color = (1, 1, 1)\n}\n",
    )
    .unwrap();
    let stage = SceneStage::open(&scene, "", &folder.path().join("scratch")).unwrap();
    for (name, says) in [
        ("Sky", "float inputs:intensity = 2"),
        ("Flicker", "float inputs:intensity = 2"),
        ("Lamp", "double inputs:intensity = 2"),
        ("Lamp", "float inputs:intensity = None"),
        ("Paint", "color3f inputs:color = (1, 0, 0)"),
    ] {
        let overrides = format!("#usda 1.0\nover \"{name}\" {{\n{says}\n}}\n");
        assert!(
            !stage.move_by_overrides(&overrides).unwrap(),
            "{name}: {says}"
        );
    }
}

#[test]
fn a_light_whose_color_the_scene_declares_as_three_floats_is_colored_in_place() {
    let folder = tempfile::tempdir().unwrap();
    let scene = folder.path().join("lamp.usda");
    std::fs::write(
        &scene,
        "#usda 1.0\ndef SphereLight \"Lamp\" {\n float3 inputs:color = (1, 1, 1)\n}\n",
    )
    .unwrap();
    let stage = SceneStage::open(&scene, "", &folder.path().join("scratch")).unwrap();
    let red = "#usda 1.0\nover \"Lamp\" {\n color3f inputs:color = (1, 0, 0)\n}\n";

    assert!(stage.move_by_overrides(red).unwrap());

    let moved = [("/Lamp".to_owned(), "inputs:color".to_owned())];
    let shining = stage.prims_moved(&moved).unwrap().unwrap().shining;
    assert_eq!(shining["/Lamp"].light.color, [1.0, 0.0, 0.0]);
    assert_eq!(stage.drawing().unwrap().lights[0].color, [1.0, 0.0, 0.0]);
}

#[test]
fn what_hangs_under_a_light_that_only_shines_otherwise_has_nothing_drawn_whole() {
    let folder = tempfile::tempdir().unwrap();
    let scene = folder.path().join("lamp.usda");
    std::fs::write(
        &scene,
        "#usda 1.0\ndef SphereLight \"Lamp\" {\n def DomeLight \"Sky\" {\n }\n}\n\
         def Mesh \"Cup\" {\n point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0)]\n \
         int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0, 1, 2]\n}\n",
    )
    .unwrap();
    let stage = SceneStage::open(&scene, "", &folder.path().join("scratch")).unwrap();
    stage.drawing().unwrap();
    let lit = "#usda 1.0\nover \"Lamp\" {\n float inputs:intensity = 2\n}\n";
    assert!(stage.move_by_overrides(lit).unwrap());

    let hidden = hidden_in_place_by(&stage, &format!("{lit}over \"Cup\" {{\n{HIDDEN}\n}}\n"));

    assert_eq!(hidden, Some(vec!["/Cup".to_owned()]));
}
