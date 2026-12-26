// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Preview Surface whose opacity reads the alpha of an image is see-through only where the
//! image is: one read from an image whose every texel is opaque is the value 1, so its mesh is
//! laid out once, among the solid ones, as a glass is not.

use std::path::Path;

use _native::scene_drawing::{MaterialInput, OpacityMode, SceneDrawing};
use _native::scene_stage::SceneStage;

/// A triangle whose material reads its color and opacity from `image`, repeated as `wrap` says,
/// its alpha scaled by `alpha_scale`.
fn a_scene_reading_its_opacity_from(
    folder: &Path,
    image: &str,
    wrap: &str,
    alpha_scale: f32,
) -> SceneDrawing {
    let source = folder.join("scene.usda");
    std::fs::write(
        &source,
        format!(
            r#"#usda 1.0
def Xform "World"
{{
    def Mesh "Wall" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {{
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        rel material:binding = </World/Looks/Brick>
    }}

    def Scope "Looks"
    {{
        def Material "Brick"
        {{
            token outputs:surface.connect = </World/Looks/Brick/Surface.outputs:surface>

            def Shader "Surface"
            {{
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor.connect = </World/Looks/Brick/Image.outputs:rgb>
                float inputs:opacity.connect = </World/Looks/Brick/Image.outputs:a>
                token outputs:surface
            }}

            def Shader "Image"
            {{
                uniform token info:id = "UsdUVTexture"
                asset inputs:file = @{image}@
                token inputs:wrapS = "{wrap}"
                token inputs:wrapT = "{wrap}"
                float4 inputs:scale = (1, 1, 1, {alpha_scale})
                float3 outputs:rgb
                float outputs:a
            }}
        }}
    }}
}}
"#
        ),
    )
    .unwrap();
    SceneStage::open(&source, "", &folder.join("scratch"))
        .unwrap()
        .drawing()
        .unwrap()
}

/// Two images of 2 x 2 texels in `folder`: one opaque in every texel, one a little transparent
/// in its last.
fn write_the_images(folder: &Path) {
    let mut texels = [255_u8; 16];
    write_rgba_png(&folder.join("solid.png"), &texels);
    texels[15] = 254;
    write_rgba_png(&folder.join("worn.png"), &texels);
}

fn write_rgba_png(path: &Path, texels: &[u8]) {
    image::save_buffer(path, texels, 2, 2, image::ExtendedColorType::Rgba8).unwrap();
}

/// Fail-without-fix: every surface whose color image carries an alpha channel is laid out twice
/// and blended, which is each of the 1,296 meshes of Amazon's Bistro.
#[test]
fn an_opacity_read_from_an_image_opaque_in_every_texel_is_one() {
    let folder = tempfile::tempdir().unwrap();
    write_the_images(folder.path());

    let drawing = a_scene_reading_its_opacity_from(folder.path(), "solid.png", "repeat", 1.0);

    assert_eq!(drawing.materials[0].opacity, MaterialInput::Value(1.0));
    assert!(matches!(
        drawing.materials[0].base_color,
        MaterialInput::Texture(_)
    ));
}

#[test]
fn an_opacity_read_from_an_image_transparent_in_one_texel_is_read_from_it() {
    let folder = tempfile::tempdir().unwrap();
    write_the_images(folder.path());

    let drawing = a_scene_reading_its_opacity_from(folder.path(), "worn.png", "repeat", 1.0);

    assert!(matches!(
        drawing.materials[0].opacity,
        MaterialInput::Texture(_)
    ));
}

#[test]
fn an_opacity_read_as_black_past_a_solid_images_edges_is_read_from_it() {
    let folder = tempfile::tempdir().unwrap();
    write_the_images(folder.path());

    let drawing = a_scene_reading_its_opacity_from(folder.path(), "solid.png", "black", 1.0);

    assert!(matches!(
        drawing.materials[0].opacity,
        MaterialInput::Texture(_)
    ));
}

/// Fail-without-fix: the surface is drawn as a glass of opacity 0.5.
#[test]
fn an_opacity_scaled_under_one_is_read_from_its_image() {
    let folder = tempfile::tempdir().unwrap();
    write_the_images(folder.path());

    let drawing = a_scene_reading_its_opacity_from(folder.path(), "solid.png", "repeat", 0.5);

    assert!(matches!(
        drawing.materials[0].opacity,
        MaterialInput::Texture(_)
    ));
}

/// Fail-without-fix: a leaf's card reflects light where its image is transparent, a pale sheet.
#[test]
fn an_opacity_read_from_an_image_fades_all_the_light_where_no_mode_is_named() {
    let folder = tempfile::tempdir().unwrap();
    write_the_images(folder.path());
    let mode_of = |image: &str| {
        a_scene_reading_its_opacity_from(folder.path(), image, "repeat", 1.0).materials[0]
            .opacity_mode
    };

    assert_eq!(mode_of("worn.png"), OpacityMode::Presence);
    assert_eq!(mode_of("solid.png"), OpacityMode::Transparent);
}
