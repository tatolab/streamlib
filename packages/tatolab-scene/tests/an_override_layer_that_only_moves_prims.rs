// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An override layer that only moves prims names each it moves, and a drawing with those placed
//! again is the one the stage lays out whole. One that changes anything else names none.

use std::path::Path;

use _native::drawing_textures::{DrawingTextures, EarlierLayout};
use _native::scene_stage::SceneStage;

const A_BENCH_WITH_A_CUP_USDA: &str = r#"#usda 1.0
def Xform "World"
{
    def Xform "Bench"
    {
        double3 xformOp:translate = (1, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Mesh "Cup"
        {
            point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
            int[] faceVertexCounts = [4]
            int[] faceVertexIndices = [0, 1, 2, 3]
        }

        def SphereLight "Lamp"
        {
        }

        def DomeLight "Debug"
        {
            token visibility = "invisible"
        }
    }

    def Xform "Clock"
    {
        double3 xformOp:translate.timeSamples = { 0: (0, 0, 0), 4: (0, 0, 8) }
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def Xform "Pattern"
    {
        double3 xformOp:translate = (0, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Xform "Inner"
        {
        }
    }

    def "Copy" (
        references = </World/Pattern>
    )
    {
    }
}
"#;

fn a_stage(folder: &Path, overrides: &str) -> SceneStage {
    let path = folder.join("bench.usda");
    std::fs::write(&path, A_BENCH_WITH_A_CUP_USDA).unwrap();
    SceneStage::open(&path, overrides, &folder.join("scratch")).unwrap()
}

/// An override layer saying `opinions` of the prim `name` under `/World`.
fn of(name: &str, opinions: &str) -> String {
    format!(
        "#usda 1.0\nover \"World\"\n{{\n    over \"{name}\"\n    {{\n        {opinions}\n    }}\n}}\n"
    )
}

/// What `overrides` alone moves of a stage holding `held`, as `<prim>.<attribute>`.
fn moved_from(held: &str, overrides: &str) -> Option<Vec<String>> {
    let folder = tempfile::tempdir().unwrap();
    let moved = a_stage(folder.path(), held)
        .prims_alone_moved_by_overrides(overrides)
        .unwrap()?;
    let mut moved: Vec<_> = (moved.into_iter())
        .map(|(prim, attribute)| format!("{prim}.{attribute}"))
        .collect();
    moved.sort_unstable();
    Some(moved)
}

const AT_TWO: &str = "double3 xformOp:translate = (2, 0, 0)";
const TURNED: &str = "double3 xformOp:rotateXYZ = (0, 90, 0)\n        \
     uniform token[] xformOpOrder = [\"xformOp:translate\", \"xformOp:rotateXYZ\"]";

#[test]
fn an_override_layer_that_only_moves_prims_names_each_attribute_that_moves_one() {
    let translate = "/World/Bench.xformOp:translate".to_owned();
    let bench_at_two = of("Bench", AT_TWO);
    for (held, overrides) in [("", bench_at_two.as_str()), (&bench_at_two, "")] {
        assert_eq!(
            moved_from(held, overrides),
            Some(vec![translate.clone()]),
            "{held:?} to {overrides:?}"
        );
    }
    assert_eq!(
        moved_from("", &of("Bench", TURNED)),
        Some(vec![
            "/World/Bench.xformOp:rotateXYZ".to_owned(),
            "/World/Bench.xformOpOrder".to_owned(),
        ])
    );
    assert_eq!(
        moved_from("", &of("Bench", "token visibility = \"invisible\"")),
        Some(vec!["/World/Bench.visibility".to_owned()])
    );
}

#[test]
fn an_override_layer_written_otherwise_with_the_same_places_moves_nothing() {
    let written_otherwise = of("Bench", "double3 xformOp:translate = (2.0, 0.0, 0.0) ")
        .replace("    ", "\t")
        .replace("}\n", "}\n\n");
    assert_eq!(
        moved_from(&of("Bench", AT_TWO), &written_otherwise),
        Some(Vec::new())
    );
}

#[test]
fn an_override_layer_that_does_more_than_move_prims_names_none() {
    for overrides in [
        of(
            "Bench",
            "token visibility.timeSamples = { 0: \"invisible\" }",
        ),
        of("Bench", &format!("{AT_TWO}\n        token note = \"x\"")),
        of(
            "Bench",
            "double3 xformOp:translate.timeSamples = { 0: (0, 0, 0) }",
        ),
        of("Bench", "def Xform \"Saucer\" {\n}"),
        // No such prim, one an animation plays, and one another composes, itself or from under it.
        of("Shelf", AT_TWO),
        of("Clock", AT_TWO),
        of("Pattern", AT_TWO),
        of("Pattern", &format!("over \"Inner\" {{\n{AT_TWO}\n}}")),
        "#usda 1.0\n(\n    upAxis = \"Z\"\n)\n".to_owned(),
        "#usda 1.0\nover \"World\" {".to_owned(),
    ] {
        assert_eq!(moved_from("", &overrides), None, "{overrides}");
    }
    assert_eq!(
        moved_from(&of("Clock", AT_TWO), ""),
        None,
        "the animation the edit hid plays again"
    );
}

#[test]
fn a_prim_an_edit_makes_others_compose_is_found_by_the_next_change() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    let bench_at_two = of("Bench", AT_TWO);
    let moves = |overrides: &str| stage.prims_alone_moved_by_overrides(overrides).unwrap();
    assert!(moves(&bench_at_two).is_some());

    let copied = "over \"World\"\n{\n    def \"Another\" (\n        references = </World/Bench>\n    )\n    {\n    }\n";
    let with_a_copy = bench_at_two.replace("over \"World\"\n{\n", copied);
    stage
        .replace_overrides(&with_a_copy.replace("(2, 0, 0)", "(1, 0, 0)"))
        .unwrap();

    assert_eq!(moves(&with_a_copy), None);
}

#[test]
fn a_drawing_with_what_an_override_layer_moves_placed_again_is_the_one_laid_out_whole() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    let laid_out = |earlier: Option<&DrawingTextures>| {
        let earlier = earlier.map_or_else(EarlierLayout::default, DrawingTextures::earlier_layout);
        DrawingTextures::of(&stage.drawing().unwrap(), earlier)
    };

    let mut drawn = laid_out(None);
    let lamp = |said: &str| of("Bench", &format!("{AT_TWO}\nover \"Lamp\" {{\n{said}\n}}"));
    for overrides in [
        of("Bench", AT_TWO),
        of("Bench", TURNED),
        lamp("float inputs:intensity = 4"),
        lamp("float inputs:radius = 2\ncolor3f inputs:color = (1, 0, 0)"),
        String::new(),
    ] {
        let moved = (stage.prims_alone_moved_by_overrides(&overrides))
            .unwrap()
            .unwrap();
        stage.replace_overrides(&overrides).unwrap();
        let prims = stage.prims_moved(&moved).unwrap().unwrap();
        let placed = drawn.with_prims_moved(&prims).unwrap();

        assert_ne!(placed, drawn, "{overrides}");
        drawn = laid_out(Some(&drawn));
        assert_eq!(placed, drawn, "{overrides}");
    }
}

#[test]
fn prims_moved_again_by_the_next_override_layer_stand_where_a_stage_opened_with_it_has_them() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_stage(folder.path(), "");
    stage.drawing().unwrap();
    let with_the_cup = |bench: u8, cup: u8| {
        of(
            "Bench",
            &format!(
                "double3 xformOp:translate = ({bench}, 0, 0)\n        over \"Cup\"\n        {{\n            \
                 double3 xformOp:translate = (0, {cup}, 0)\n            \
                 uniform token[] xformOpOrder = [\"xformOp:translate\"]\n        }}"
            ),
        )
    };
    let turned_the_other_way = TURNED.replace(
        "\"xformOp:translate\", \"xformOp:rotateXYZ\"",
        "\"xformOp:rotateXYZ\", \"xformOp:translate\"",
    );
    assert_ne!(turned_the_other_way, TURNED);
    let in_turn = [
        (of("Bench", AT_TWO), true),
        (of("Bench", "double3 xformOp:translate = (3, 0, 0)"), true),
        (with_the_cup(3, 1), true),
        (with_the_cup(4, 1), true),
        // One replaced before it is drawn moves the cup the bench holds.
        (with_the_cup(4, 2), false),
        (with_the_cup(5, 2), true),
        (of("Bench", TURNED), true),
        // The same operations, applied the other way around.
        (of("Bench", &turned_the_other_way), true),
    ];
    for (overrides, is_drawn) in in_turn {
        let moved = (stage.prims_alone_moved_by_overrides(&overrides))
            .unwrap()
            .unwrap();
        stage.replace_overrides(&overrides).unwrap();
        if !is_drawn {
            continue;
        }
        let opened_in = tempfile::tempdir().unwrap();
        let opened = a_stage(opened_in.path(), &overrides);
        opened.drawing().unwrap();

        let worlds = |stage: &SceneStage| stage.prims_moved(&moved).unwrap().unwrap().worlds;
        let now = worlds(&stage);

        assert!(!now.is_empty(), "{overrides}");
        for (path, world) in &worlds(&opened) {
            assert_eq!(now.get(path), Some(world), "{path} under {overrides}");
        }
    }
}

#[test]
fn a_dome_light_that_is_drawn_has_a_move_of_what_holds_it_laid_out_whole() {
    let folder = tempfile::tempdir().unwrap();
    let shown = of(
        "Bench",
        "over \"Debug\"\n        {\n            token visibility = \"inherited\"\n        }",
    );
    let stage = a_stage(folder.path(), &shown);
    let moved = [("/World/Bench".to_owned(), "xformOp:translate".to_owned())];

    assert!(stage.prims_moved(&moved).unwrap().is_none());
}

#[test]
fn a_prim_others_inherit_through_a_file_the_scene_refers_to_is_not_moved_alone() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("part.usda"),
        r#"#usda 1.0
(
    defaultPrim = "Part"
)
def Xform "Part"
{
    def Xform "Shape"
    {
    }

    def Xform "Like" (
        inherits = </Part/Shape>
    )
    {
    }
}
"#,
    )
    .unwrap();
    let scene = folder.path().join("scene.usda");
    std::fs::write(
        &scene,
        "#usda 1.0\ndef \"World\" (\n    references = @./part.usda@\n)\n{\n}\n",
    )
    .unwrap();
    let stage = SceneStage::open(&scene, "", &folder.path().join("scratch")).unwrap();
    let placed = |name| {
        let overrides = of(
            name,
            &format!("{AT_TWO}\n        uniform token[] xformOpOrder = [\"xformOp:translate\"]"),
        );
        stage.prims_alone_moved_by_overrides(&overrides).unwrap()
    };

    assert_eq!(placed("Shape"), None);
    assert!(placed("Like").is_some());
}
