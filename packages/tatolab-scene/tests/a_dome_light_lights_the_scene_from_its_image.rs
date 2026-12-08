// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A dome light's latitude-longitude image is decoded at load and laid out with the turn that
//! takes a direction in the stage's space into the image's frame: the dome's own rotation, its
//! pole along its +Y, or its +Z where its `poleAxis` or the stage's up axis says so. Its light
//! record says it is lit from the image; a dome whose image cannot be read is named with why.

use std::io::Cursor;
use std::path::Path;

use _native::drawing_textures::{DrawingTextures, EarlierLayout, TEXELS_PER_LIGHT};
use _native::scene_drawing::SceneDrawing;
use _native::scene_stage::SceneStage;

/// A 2x1 Radiance HDR image.
fn a_radiance_hdr() -> Vec<u8> {
    let texels = vec![6.0, 0.5, 40.0, 0.25, 0.125, 1.0];
    let image =
        image::DynamicImage::ImageRgb32F(image::Rgb32FImage::from_raw(2, 1, texels).unwrap());
    let mut encoded = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut encoded), image::ImageFormat::Hdr)
        .unwrap();
    encoded
}

/// The drawing of a stage of `up_axis` holding `lights`, with `sky.hdr` written beside it.
fn drawing_of(folder: &Path, up_axis: &str, lights: &str) -> SceneDrawing {
    std::fs::write(folder.join("sky.hdr"), a_radiance_hdr()).unwrap();
    let layer = folder.join("lit.usda");
    std::fs::write(
        &layer,
        format!(
            "#usda 1.0\n(\n    defaultPrim = \"World\"\n    upAxis = \"{up_axis}\"\n)\n\n\
             def Xform \"World\"\n{{\n{lights}\n}}\n"
        ),
    )
    .unwrap();
    SceneStage::open(&layer, "", &folder.join("scratch"))
        .unwrap()
        .drawing()
        .unwrap()
}

/// A dome light named `name` reading `texture`, with `more` authored on it.
fn a_dome(name: &str, texture: &str, more: &str) -> String {
    format!(
        "    def DomeLight \"{name}\"\n    {{\n        asset inputs:texture:file = @{texture}@\n\
         {more}\n    }}\n"
    )
}

fn the_turn_into_the_image(drawing: &SceneDrawing) -> [[f32; 3]; 3] {
    let textures = DrawingTextures::of(drawing, EarlierLayout::default());
    let environment = textures
        .environment
        .expect("the dome lights the scene from its image");
    environment
        .into_the_image
        .map(|row| row.map(|value| (value * 1e4).round() / 1e4 + 0.0))
}

#[test]
fn a_turned_dome_turns_its_image_with_it() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of(
        folder.path(),
        "Y",
        &a_dome(
            "Sky",
            "./sky.hdr",
            "        float3 xformOp:rotateXYZ = (0, 90, 0)\n        \
             uniform token[] xformOpOrder = [\"xformOp:rotateXYZ\"]",
        ),
    );

    assert!(
        drawing.unreadable_textures.is_empty(),
        "{:?}",
        drawing.unreadable_textures
    );
    let environment = drawing.environment.as_ref().unwrap();
    assert_eq!(
        (environment.texture.width, environment.texture.height),
        (2, 1)
    );
    assert!(environment.texture.texels.is_float());
    // Turned a quarter about +Y, the dome's +X lies along the stage's -Z and its +Z along +X,
    // so the stage's +X looks into the middle of the image.
    assert_eq!(
        the_turn_into_the_image(&drawing),
        [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
    );
}

#[test]
fn a_dome_whose_pole_is_its_z_axis_has_its_image_top_along_it() {
    let folder = tempfile::tempdir().unwrap();
    let pole_z = drawing_of(
        folder.path(),
        "Y",
        &a_dome("Sky", "./sky.hdr", "        uniform token poleAxis = \"Z\""),
    );
    let z_up = drawing_of(folder.path(), "Z", &a_dome("Sky", "./sky.hdr", ""));
    let pole_y_on_a_z_up_stage = drawing_of(
        folder.path(),
        "Z",
        &a_dome("Sky", "./sky.hdr", "        uniform token poleAxis = \"Y\""),
    );

    // The image's top row along the stage's +Z, and the middle of the image along its -Y.
    let pole_along_z = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]];
    assert_eq!(the_turn_into_the_image(&pole_z), pole_along_z);
    assert_eq!(
        the_turn_into_the_image(&z_up),
        pole_along_z,
        "poleAxis follows the stage"
    );
    assert_eq!(
        the_turn_into_the_image(&pole_y_on_a_z_up_stage),
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    );
}

#[test]
fn only_the_first_dome_with_an_image_says_it_is_lit_from_it() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of(
        folder.path(),
        "Y",
        &format!(
            "    def DomeLight \"Flat\"\n    {{\n    }}\n{}{}",
            a_dome("Sky", "./sky.hdr", ""),
            a_dome("Second", "./sky.hdr", "")
        ),
    );

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let lit_from_the_image: Vec<f32> = (0..3)
        .map(|light| {
            let colour_texel = textures.first_light_texel + light * TEXELS_PER_LIGHT + 1;
            textures.records.texels[colour_texel * 4 + 3]
        })
        .collect();
    assert_eq!(lit_from_the_image, [0.0, 1.0, 0.0]);
}

#[test]
fn a_dome_image_that_cannot_be_read_is_named_with_why_and_lights_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let missing = drawing_of(folder.path(), "Y", &a_dome("Sky", "./nowhere.hdr", ""));
    let mirrored_ball = drawing_of(
        folder.path(),
        "Y",
        &a_dome(
            "Sky",
            "./sky.hdr",
            "        token inputs:texture:format = \"mirroredBall\"",
        ),
    );

    for (drawing, why) in [(&missing, "cannot be read"), (&mirrored_ball, "latlong")] {
        assert!(drawing.environment.is_none());
        let [unreadable] = drawing.unreadable_textures.as_slice() else {
            panic!("{:?}", drawing.unreadable_textures)
        };
        assert!(unreadable.reason.contains(why), "{}", unreadable.reason);
    }
}
