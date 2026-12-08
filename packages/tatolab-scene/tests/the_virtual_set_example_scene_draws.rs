// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The virtual-set example's news studio, which Scene Render is graded against, opens and draws
//! with every texture read, the presenter's card, the shot's camera and its studio lights: the
//! key first, so the card's shadow falls from it, then the fill, the spots with their cones and
//! the dome; and its LED strips and screen light it as rect lights.

use std::path::{Path, PathBuf};

use _native::scene_drawing::DrawnLightKind;
use _native::scene_stage::SceneStage;

fn the_virtual_set_scene() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/virtual-set/scenes/virtual_set.usda")
        .canonicalize()
        .unwrap()
}

#[test]
fn the_virtual_set_draws_its_studio_with_the_key_light_first() {
    let folder = tempfile::tempdir().unwrap();
    let stage =
        SceneStage::open(&the_virtual_set_scene(), "", &folder.path().join("scratch")).unwrap();
    let drawing = stage.drawing().unwrap();

    assert!(
        drawing.unreadable_textures.is_empty(),
        "{:?}",
        drawing.unreadable_textures
    );
    assert!(!drawing.meshes.is_empty());
    assert_eq!(
        drawing
            .cards
            .iter()
            .map(|card| card.path.as_str())
            .collect::<Vec<_>>(),
        ["/Set/Presenter"]
    );
    assert_eq!(
        drawing.camera.as_ref().map(|camera| camera.path.as_str()),
        Some("/Set/Shot")
    );

    let key = &drawing.lights[0];
    assert_eq!(key.path, "/Set/Key");
    assert!(matches!(key.kind, DrawnLightKind::Rect { .. }), "{key:?}");
    let light = |path: &str| {
        drawing
            .lights
            .iter()
            .find(|light| light.path == path)
            .unwrap_or_else(|| panic!("no {path} in {:?}", drawing.lights))
    };
    assert!(matches!(
        light("/Set/Fill").kind,
        DrawnLightKind::Rect { .. }
    ));
    assert_eq!(
        light("/Set/Environment").kind,
        DrawnLightKind::Dome { pole_is_z: false }
    );
    let environment = drawing
        .environment
        .as_ref()
        .expect("the set's dome light lights it from its HDRI");
    assert_eq!(drawing.lights[environment.light].path, "/Set/Environment");
    assert!(
        environment.texture.path.ends_with("studio_small_09_2k.hdr"),
        "{}",
        environment.texture.path
    );
    assert!(environment.texture.texels.is_float());
    for spot in [
        "Can0", "Can1", "Can2", "Can3", "Can4", "Wash0", "Wash1", "Wash2", "Wash3",
    ] {
        let spot = light(&format!("/Set/{spot}"));
        assert!(
            matches!(spot.kind, DrawnLightKind::Sphere { .. }),
            "{spot:?}"
        );
        assert!(spot.cone_angle_degrees.is_some(), "{spot:?}");
        assert!(
            spot.cone_softness > 0.3 && spot.cone_softness <= 1.0,
            "{spot:?}"
        );
    }
}

#[test]
fn the_virtual_set_s_strips_and_screen_light_it_as_rect_lights_that_normalize_their_power() {
    let folder = tempfile::tempdir().unwrap();
    let stage =
        SceneStage::open(&the_virtual_set_scene(), "", &folder.path().join("scratch")).unwrap();
    let drawing = stage.drawing().unwrap();
    let fixtures: Vec<_> = drawing
        .lights
        .iter()
        .filter(|light| {
            [
                "/Set/SlatLed",
                "/Set/ScreenLight",
                "/Set/DeskLed",
                "/Set/RiserLed",
            ]
            .iter()
            .any(|name| light.path.starts_with(name))
        })
        .collect();
    assert_eq!(fixtures.len(), 25, "{fixtures:?}");
    for fixture in fixtures {
        let DrawnLightKind::Rect { width, height } = fixture.kind else {
            panic!("{fixture:?} is no rect light");
        };
        // Each sends its strip's own glow: a radiance of at most 12, its colour's brightest channel.
        let brightest = fixture.color.iter().copied().fold(0.0_f32, f32::max);
        assert!(width * height > 0.0 && brightest == 1.0, "{fixture:?}");
        assert!(
            fixture.intensity > 2.0 && fixture.intensity <= 12.0 + 1e-2,
            "{fixture:?}"
        );
    }
}
