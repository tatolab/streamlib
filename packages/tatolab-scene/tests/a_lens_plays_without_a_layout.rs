// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A camera whose file pulls its focus, zooms or opens its iris over time plays that, as a wire
//! into one of them drives it, from the drawing before, with the scene not laid out again.

use std::path::Path;

use _native::drawing_textures::{DrawingTextures, EarlierLayout};
use _native::scene_stage::SceneStage;

const A_SHOT_USDA: &str = r#"#usda 1.0
(
    timeCodesPerSecond = 1
)
def Xform "World"
{
    def Mesh "Tile"
    {
        point3f[] points = [(0, 0, 0), (9, 0, 0), (0, 0, 9)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
    }

    def Camera "Shot"
    {
        double3 xformOp:translate.timeSamples = { 0: (0, 2, 9), 4: (4, 2, 9) }
        uniform token[] xformOpOrder = ["xformOp:translate"]
        float focalLength.timeSamples = { 0: 24, 4: 50 }
        float focusDistance.timeSamples = { 0: 2, 4: 10 }
        float fStop = 1.4
    }

    def Camera "Other"
    {
        float focusDistance = 7
    }

    def Xform "NoCamera"
    {
        float focusDistance.timeSamples = { 0: 2, 4: 10 }
    }
}
"#;

fn open(folder: &Path) -> SceneStage {
    let file = folder.join("shot.usda");
    std::fs::write(&file, A_SHOT_USDA).unwrap();
    SceneStage::open(&file, "", &folder.join("added")).unwrap()
}

/// Where along X each camera stands, its focal length, its f-stop and the distance it is focused at.
fn lenses(drawing: &DrawingTextures) -> Vec<(String, [f64; 4])> {
    (drawing.cameras.iter())
        .map(|camera| {
            let [across, ..]: [f64; 3] = camera.world.transform([0.0, 0.0, 0.0].into()).into();
            let lens = [camera.focal_length, camera.f_stop, camera.focus_distance].map(f64::from);
            (
                camera.path.clone(),
                [across, lens[0], lens[1], lens[2]].map(|of| (of * 1e3).round() / 1e3),
            )
        })
        .collect()
}

/// Mental-revert: without the lens among what an animation plays, a pull of focus in a file never
/// shows; without it among what is moved, each picture of one lays the whole scene out again.
#[test]
fn a_pull_of_focus_and_a_zoom_play_with_the_camera_that_travels() {
    let folder = tempfile::tempdir().unwrap();
    let stage = open(folder.path());
    stage.play("/", &[], &[], 0.0).unwrap();
    let driven = stage.attributes_played_under("/");
    assert_eq!(driven.len(), 3, "{driven:?}");
    let mut drawing = DrawingTextures::of(&stage.drawing().unwrap(), EarlierLayout::default());

    for (seconds, expected) in [
        (0.0, [0.0, 24.0, 1.4, 2.0]),
        (1.0, [1.0, 30.5, 1.4, 4.0]),
        (4.0, [4.0, 50.0, 1.4, 10.0]),
        (2.0, [2.0, 37.0, 1.4, 6.0]),
    ] {
        stage.play("/", &[], &[], seconds).unwrap();
        let prims = stage.prims_moved(&driven).unwrap().expect("a lens alone");
        drawing = drawing.with_prims_moved(&prims).expect("drawn before");
        let shown = lenses(&drawing);
        assert!(
            shown.contains(&("/World/Shot".to_owned(), expected)),
            "{shown:?}"
        );
        assert!(shown.contains(&("/World/Other".to_owned(), [0.0, 50.0, 0.0, 7.0])));
    }
    let laid_out = DrawingTextures::of(&stage.drawing().unwrap(), EarlierLayout::default());
    assert_eq!(lenses(&laid_out), lenses(&drawing));
}

/// Mental-revert: a wire into a lens, which no animation plays, is read from the stage; the same
/// name on a prim that is no camera is not a lens.
#[test]
fn a_wire_pulls_the_focus_of_a_camera_and_of_nothing_else() {
    let folder = tempfile::tempdir().unwrap();
    let stage = open(folder.path());
    let drawing = DrawingTextures::of(&stage.drawing().unwrap(), EarlierLayout::default());
    let wired = |prim: &str| vec![(prim.to_owned(), "focusDistance".to_owned())];
    for distance in [3.0, 5.0] {
        stage
            .drive("/World/Other", "focusDistance", distance)
            .unwrap();
        let prims = stage.prims_moved(&wired("/World/Other")).unwrap().unwrap();
        let shown = lenses(&drawing.with_prims_moved(&prims).unwrap());
        assert!(
            shown.contains(&("/World/Other".to_owned(), [0.0, 50.0, 0.0, distance])),
            "{shown:?}"
        );
    }
    assert!(
        stage
            .prims_moved(&wired("/World/NoCamera"))
            .unwrap()
            .is_none()
    );
}
