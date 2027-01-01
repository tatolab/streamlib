// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An override layer that only moves prims places them before the stage takes it in, where a stage
//! opened with that layer has them, and whatever is read or changed of the stage after has it.

use std::path::Path;

use _native::scene_stage::{PoseEdit, SceneStage};

const A_BENCH_WITH_A_CUP_USDA: &str = r#"#usda 1.0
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
    let opened = a_stage(folder.path(), overrides);
    if !moved.is_empty() {
        let worlds = |stage: &SceneStage| stage.prims_moved(moved).unwrap().unwrap().worlds;
        let now = worlds(stage);
        for (path, world) in &worlds(&opened) {
            assert_eq!(now.get(path), Some(world), "{path} under {overrides}");
        }
    }
    for path in [BENCH, CUP, LAMP] {
        assert_eq!(
            stage.pivot_and_axes_of(path).unwrap(),
            opened.pivot_and_axes_of(path).unwrap(),
            "{path} under {overrides}"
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

        for path in [BENCH, CUP, LAMP] {
            let world = |stage: &SceneStage| stage.world_transform_of(path).unwrap();
            assert_eq!(
                stage.pivot_and_axes_of(path).unwrap(),
                opened.pivot_and_axes_of(path).unwrap(),
                "{path} after {name}"
            );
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
        saying(&at(2), "token visibility = \"invisible\"", ""),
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
