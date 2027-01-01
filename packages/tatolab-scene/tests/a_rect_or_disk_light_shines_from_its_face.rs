// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A rect or disk light's record holds the face it shines from, as the halves of its sides
//! along the light's +X and +Y in the stage's space; one that normalizes its power holds its
//! intensity over its area; and a rect light's image is read into the images, its record naming
//! it by its index, or named with why where it cannot be read. A sphere light's record holds how much it
//! shines in each direction, and a distant light's what a surface facing it is lit by, as USD and
//! Cycles light it.

use std::io::Cursor;
use std::path::Path;

use _native::drawing_textures::{DrawingTextures, EarlierLayout, TEXELS_PER_LIGHT};
use _native::scene_drawing::{DrawnLightKind, SceneDrawing};
use _native::scene_stage::SceneStage;

/// A 2x2 image, its left column red and its right one blue.
fn a_red_and_blue_png() -> Vec<u8> {
    let red_then_blue = [255, 0, 0, 255, 0, 0, 255, 255];
    let image = image::RgbaImage::from_raw(2, 2, red_then_blue.repeat(2)).unwrap();
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}

/// The drawing of a stage holding `lights`, with `screen.png` written beside it.
fn drawing_of(folder: &Path, lights: &str) -> SceneDrawing {
    std::fs::write(folder.join("screen.png"), a_red_and_blue_png()).unwrap();
    let layer = folder.join("lit.usda");
    std::fs::write(
        &layer,
        format!(
            "#usda 1.0\n(\n    defaultPrim = \"World\"\n    upAxis = \"Y\"\n)\n\n\
             def Xform \"World\"\n{{\n{lights}\n}}\n"
        ),
    )
    .unwrap();
    SceneStage::open(&layer, "", &folder.join("scratch"))
        .unwrap()
        .drawing()
        .unwrap()
}

/// The texels of light `light`'s record.
fn record_of(textures: &DrawingTextures, light: usize) -> Vec<[f32; 4]> {
    let first = textures.first_light_texel + light * TEXELS_PER_LIGHT;
    (first..first + TEXELS_PER_LIGHT)
        .map(|texel| {
            std::array::from_fn(|component| textures.records.texels[texel * 4 + component])
        })
        .collect()
}

fn rounded(texel: [f32; 4]) -> [f32; 4] {
    texel.map(|value| (value * 1e4).round() / 1e4 + 0.0)
}

#[test]
fn a_rect_light_holds_its_face_turned_and_scaled_as_it_stands() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of(
        folder.path(),
        "    def RectLight \"Strip\"\n    {\n        float inputs:width = 2\n        \
         float inputs:height = 0.5\n        float inputs:intensity = 3\n        \
         double3 xformOp:translate = (1, 2, 3)\n        \
         float3 xformOp:rotateXYZ = (0, 90, 0)\n        \
         float3 xformOp:scale = (1, 2, 1)\n        \
         uniform token[] xformOpOrder = [\"xformOp:translate\", \"xformOp:rotateXYZ\", \"xformOp:scale\"]\n    }\n",
    );
    assert_eq!(drawing.lights.len(), 1);
    assert_eq!(drawing.lights[0].texture, None);
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let record = record_of(&textures, 0);
    assert_eq!(
        record[0][..2],
        [2.0, 3.0],
        "a rect light that does not normalize keeps its intensity"
    );
    assert_eq!(rounded(record[2]), [1.0, 2.0, 3.0, 0.0]);
    // A quarter turn about Y takes its +X to -Z and its -Z, which it faces, to -X;
    // beside it, its shadow is as soft as its size makes it.
    assert_eq!(rounded(record[3]), [-1.0, 0.0, 0.0, 1.0]);
    assert_eq!(rounded(record[4]), [0.0, 0.0, -1.0, 0.0]);
    // Its height doubled by its scale along its own +Y; surfaces mirror it whole.
    assert_eq!(rounded(record[5]), [0.0, 0.5, 0.0, 1.0]);
    assert_eq!(record[6], [0.0; 4], "it shows no image");
}

#[test]
fn a_light_that_normalizes_its_power_holds_its_intensity_over_its_area() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of(
        folder.path(),
        "    def RectLight \"Panel\"\n    {\n        float inputs:width = 2\n        \
         float inputs:height = 0.5\n        float inputs:intensity = 3\n        \
         bool inputs:normalize = 1\n    }\n    \
         def DiskLight \"Can\"\n    {\n        float inputs:radius = 0.5\n        \
         float inputs:intensity = 3\n        bool inputs:normalize = 1\n    }\n",
    );
    let panel = &drawing.lights[0];
    assert_eq!(panel.intensity, 3.0);
    let can = &drawing.lights[1];
    assert!(matches!(can.kind, DrawnLightKind::Disk { radius } if radius == 0.5));
    assert!(
        (can.intensity - 3.0 / (std::f32::consts::PI * 0.25)).abs() < 1e-5,
        "{can:?}"
    );
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let record = record_of(&textures, 1);
    // A disk's half sides are its radius each way.
    assert_eq!(rounded(record[4]), [0.5, 0.0, 0.0, 0.0]);
    assert_eq!(rounded(record[5]), [0.0, 0.5, 0.0, 1.0]);
}

#[test]
fn a_rect_light_s_image_is_named_by_its_index_in_its_record() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of(
        folder.path(),
        "    def RectLight \"Screen\"\n    {\n        \
         asset inputs:texture:file = @./screen.png@\n    }\n",
    );
    assert!(
        drawing.unreadable_textures.is_empty(),
        "{:?}",
        drawing.unreadable_textures
    );
    let texture = drawing.lights[0]
        .texture
        .expect("the screen's image is read");
    assert!(drawing.textures[texture].path.ends_with("screen.png"));
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let record = record_of(&textures, 0);
    assert_eq!(record[4][3], 1.0, "an eight-bit image is sRGB");
    assert_eq!(
        record[6],
        [texture as f32, 0.0, 1.0, 0.0],
        "the record names the image by its index and says the light has one"
    );
    assert!(textures.images[texture].path.ends_with("screen.png"));
}

#[test]
fn a_rect_light_s_image_that_cannot_be_read_is_named_and_the_light_shines_plain() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of(
        folder.path(),
        "    def RectLight \"Screen\"\n    {\n        \
         asset inputs:texture:file = @./missing.png@\n    }\n",
    );
    assert_eq!(drawing.lights[0].texture, None);
    assert_eq!(drawing.unreadable_textures.len(), 1);
    assert!(drawing.unreadable_textures[0].path.ends_with("missing.png"));
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    assert_eq!(record_of(&textures, 0)[6], [0.0; 4]);
}

#[test]
fn a_sphere_light_shines_its_radiance_times_its_disk_or_a_quarter_of_its_intensity_normalized() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of(
        folder.path(),
        "    def SphereLight \"Bulb\"\n    {\n        float inputs:radius = 0.1\n        \
         float inputs:intensity = 30\n    }\n    \
         def SphereLight \"Normalized\"\n    {\n        float inputs:radius = 0.1\n        \
         float inputs:intensity = 30\n        bool inputs:normalize = 1\n    }\n    \
         def SphereLight \"Point\"\n    {\n        bool treatAsPoint = 1\n        \
         float inputs:intensity = 30\n    }\n",
    );
    let intensities: Vec<f32> = drawing.lights.iter().map(|light| light.intensity).collect();
    assert!(
        (intensities[0] - 30.0 * std::f32::consts::PI * 0.01).abs() < 1e-5,
        "{intensities:?}"
    );
    assert_eq!(intensities[1..], [7.5, 7.5]);
}

#[test]
fn a_distant_light_shines_its_radiance_over_the_disk_it_is_seen_as_or_its_intensity_normalized() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of(
        folder.path(),
        "    def DistantLight \"Sky\"\n    {\n        float inputs:angle = 20\n        \
         float inputs:intensity = 256\n    }\n    \
         def DistantLight \"Sun\"\n    {\n        float inputs:intensity = 50000\n    }\n    \
         def DistantLight \"Normalized\"\n    {\n        float inputs:angle = 20\n        \
         float inputs:intensity = 3\n        bool inputs:normalize = 1\n    }\n    \
         def DistantLight \"Point\"\n    {\n        float inputs:angle = 0\n        \
         float inputs:intensity = 3\n    }\n",
    );
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let of_each: Vec<[f32; 2]> = (0..4)
        .map(|light| {
            let texel = rounded(record_of(&textures, light)[0]);
            [texel[1], texel[3]]
        })
        .collect();
    let tangent_of_ten_degrees = 0.1763;
    assert_eq!(
        of_each,
        [
            [24.251, tangent_of_ten_degrees],
            [3.3602, 0.0046],
            [3.0, tangent_of_ten_degrees],
            [3.0, 0.0],
        ]
    );
}

#[test]
fn a_light_scaled_by_what_it_stands_in_shines_from_its_size_in_the_world() {
    let folder = tempfile::tempdir().unwrap();
    let light = |kind: &str, size: &str| {
        format!(
            "        def {kind}\n        {{\n            float inputs:intensity = 30\n            {size}\n        }}\n"
        )
    };
    let lights = [
        light("SphereLight \"Bulb\"", "float inputs:radius = 50"),
        light(
            "SphereLight \"Normalized\"",
            "float inputs:radius = 50\n            bool inputs:normalize = 1",
        ),
        light(
            "RectLight \"Panel\"",
            "float inputs:width = 200\n            float inputs:height = 50",
        ),
        light(
            "DiskLight \"Can\"",
            "float inputs:radius = 100\n            bool inputs:normalize = 1",
        ),
    ]
    .concat();
    let drawing = drawing_of(
        folder.path(),
        &format!(
            "    def Xform \"InCentimeters\"\n    {{\n        float3 xformOp:scale = (0.01, 0.01, 0.01)\n        \
             uniform token[] xformOpOrder = [\"xformOp:scale\"]\n{lights}    }}\n"
        ),
    );
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    // Each one's intensity and size, of a bulb and a can half a meter and a meter in radius, and a
    // panel two meters by a half.
    let pi = std::f32::consts::PI;
    let expected = [
        [30.0 * pi * 0.25, 0.5],
        [30.0 / 4.0, 0.5],
        [30.0, 0.5],
        [30.0 / pi, 1.0],
    ];
    for (light, [intensity, size]) in expected.into_iter().enumerate() {
        let [_, held_intensity, _, held_size] = record_of(&textures, light)[0];
        assert!(
            (held_intensity - intensity).abs() < 1e-3 && (held_size - size).abs() < 1e-5,
            "light {light} shines {held_intensity} from {held_size}, not {intensity} from {size}"
        );
    }
}

/// A glowing quad two units wide and one tall on the stage's XY plane, facing +Z, and whatever
/// `lights` holds.
fn a_glowing_screen_with(lights: &str) -> String {
    format!(
        "    def Material \"Screen\"\n    {{\n        \
         token outputs:surface.connect = </World/Screen/Surface.outputs:surface>\n        \
         def Shader \"Surface\"\n        {{\n            \
         uniform token info:id = \"UsdPreviewSurface\"\n            \
         color3f inputs:emissiveColor = (0.5, 1, 2)\n            token outputs:surface\n        }}\n    }}\n    \
         def Mesh \"Quad\" (prepend apiSchemas = [\"MaterialBindingAPI\"])\n    {{\n        \
         int[] faceVertexCounts = [4]\n        int[] faceVertexIndices = [0, 1, 2, 3]\n        \
         point3f[] points = [(-1, -0.5, 0), (1, -0.5, 0), (1, 0.5, 0), (-1, 0.5, 0)]\n        \
         rel material:binding = </World/Screen>\n    }}\n{lights}"
    )
}

/// A rect light as large as the screen at `z`, facing +Z where `turned` and -Z otherwise.
fn a_light_over_it(name: &str, z: f64, turned: bool, rest: &str) -> String {
    let turn = if turned { 180 } else { 0 };
    format!(
        "    def RectLight \"{name}\"\n    {{\n        float inputs:width = 2\n        \
         float inputs:height = 1\n        float inputs:intensity = 6\n        \
         color3f inputs:color = (0.25, 0.5, 1)\n        {rest}\n        \
         double3 xformOp:translate = (0, 0, {z})\n        \
         float3 xformOp:rotateXYZ = (0, {turn}, 0)\n        \
         uniform token[] xformOpOrder = [\"xformOp:translate\", \"xformOp:rotateXYZ\"]\n    }}\n"
    )
}

#[test]
fn a_rect_light_names_the_glowing_surface_it_stands_on() {
    let folder = tempfile::tempdir().unwrap();
    let lights = [
        a_light_over_it("OnIt", 0.01, true, ""),
        a_light_over_it("FacingAway", 0.01, false, ""),
        a_light_over_it("FarFromIt", 1.0, true, ""),
        a_light_over_it(
            "WithAnImage",
            0.01,
            true,
            "asset inputs:texture:file = @./screen.png@",
        ),
    ]
    .concat();
    let drawing = drawing_of(folder.path(), &a_glowing_screen_with(&lights));
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());
    let screen = drawing
        .materials
        .iter()
        .position(|material| material.path == "/World/Screen")
        .unwrap();
    let last_texel = |name: &str| {
        let path = format!("/World/{name}");
        let light = drawing
            .lights
            .iter()
            .position(|light| light.path == path)
            .unwrap();
        record_of(&textures, light)[6]
    };
    // Three times as bright as the surface's own glow.
    assert_eq!(last_texel("OnIt"), [0.0, 3.0, 0.0, screen as f32 + 1.0]);
    assert_eq!(last_texel("FacingAway"), [0.0; 4]);
    assert_eq!(last_texel("FarFromIt"), [0.0; 4]);
    assert_eq!(last_texel("WithAnImage"), [0.0, 0.0, 1.0, 0.0]);
}
