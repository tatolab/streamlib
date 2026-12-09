// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A camera card's `exposure`, `whiteBalance` and `tint` reach the drawing as what its video's
//! linear light is multiplied by, so its presenter can be matched to the set, and a wire into
//! one changes it live.

use std::path::Path;

use _native::scene_drawing::SceneDrawing;
use _native::scene_stage::SceneStage;

const A_SET_WITH_FOUR_CARDS_USDA: &str = r#"#usda 1.0
def Xform "Set"
{
    def CameraCard "AsItArrives"
    {
    }

    def CameraCard "Brighter"
    {
        float exposure = 1
    }

    def CameraCard "UnderTungsten"
    {
        float whiteBalance = 3200
    }

    def CameraCard "Tinted"
    {
        color3f tint = (1, 0.5, 0.25)
    }
}
"#;

fn opened(folder: &Path) -> SceneStage {
    let set = folder.join("set.usda");
    std::fs::write(&set, A_SET_WITH_FOUR_CARDS_USDA).unwrap();
    SceneStage::open(&set, "", &folder.join("scratch")).unwrap()
}

fn gain_of(drawing: &SceneDrawing, path: &str) -> [f32; 3] {
    drawing
        .cards
        .iter()
        .find(|card| card.path == path)
        .unwrap_or_else(|| panic!("no card {path} in {:?}", drawing.cards))
        .video_gain
}

fn assert_near(got: [f32; 3], want: [f32; 3], what: &str) {
    for channel in 0..3 {
        assert!(
            (got[channel] - want[channel]).abs() < 1e-4,
            "{what}: {got:?}, not {want:?}"
        );
    }
}

fn luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

#[test]
fn each_card_multiplies_its_video_by_its_exposure_white_balance_and_tint() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = opened(folder.path()).drawing().unwrap();

    assert_near(
        gain_of(&drawing, "/Set/AsItArrives"),
        [1.0; 3],
        "a card that authors none shows its video as it arrives",
    );
    assert_near(
        gain_of(&drawing, "/Set/Brighter"),
        [2.0; 3],
        "one stop brighter",
    );
    assert_near(
        gain_of(&drawing, "/Set/Tinted"),
        [1.0, 0.5, 0.25],
        "the tint multiplies each channel",
    );

    let tungsten = gain_of(&drawing, "/Set/UnderTungsten");
    assert!(
        tungsten[0] < 1.0 && tungsten[2] > 1.0,
        "balancing warm light cools the picture: {tungsten:?}"
    );
    assert!(
        (luminance(tungsten) - 1.0).abs() < 1e-4,
        "white balance keeps the picture's luminance: {tungsten:?}"
    );
}

#[test]
fn a_wire_into_a_cards_exposure_changes_its_gain_live() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(folder.path());

    stage.drive("/Set/AsItArrives", "exposure", -1.0).unwrap();
    let darker = gain_of(&stage.drawing().unwrap(), "/Set/AsItArrives");

    assert_near(darker, [0.5; 3], "one stop darker");
}

#[test]
fn a_wire_into_a_card_that_authors_no_tint_tints_all_three_channels() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(folder.path());

    stage.drive("/Set/AsItArrives", "tint", 0.5).unwrap();
    let tinted = gain_of(&stage.drawing().unwrap(), "/Set/AsItArrives");

    assert_near(tinted, [0.5; 3], "a number tints every channel by it");
}
