// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A material's OpenEXR or Radiance HDR texture decodes once, at load, to 16-bit float texels
//! that keep values above 1 and read as linear; a texture file that cannot be decoded is named
//! with why.

use std::io::Cursor;
use std::path::Path;

use _native::scene_drawing::{MaterialInput, SceneDrawing, TextureTexels};
use _native::scene_stage::SceneStage;

/// A quad bound to a Preview Surface whose base colour reads `texture` beside the layer, with
/// `inputs:sourceColorSpace` set to `colour_space` where one is given.
fn a_quad_reading(texture: &str, colour_space: Option<&str>) -> String {
    let colour_space = colour_space
        .map(|space| format!("token inputs:sourceColorSpace = \"{space}\""))
        .unwrap_or_default();
    format!(
        r#"#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{{
    def Mesh "Quad" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {{
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
        texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
            interpolation = "vertex"
        )
        rel material:binding = </World/Looks/Bright>
    }}

    def Scope "Looks"
    {{
        def Material "Bright"
        {{
            token outputs:surface.connect = </World/Looks/Bright/Surface.outputs:surface>

            def Shader "Surface"
            {{
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor.connect = </World/Looks/Bright/Image.outputs:rgb>
                token outputs:surface
            }}

            def Shader "Image"
            {{
                uniform token info:id = "UsdUVTexture"
                asset inputs:file = @{texture}@
                {colour_space}
                float3 outputs:rgb
            }}
        }}
    }}
}}
"#
    )
}

/// The drawing of a quad whose base colour reads `texture_name`, written beside it as
/// `texture_bytes`.
fn drawing_of_a_quad_reading(
    folder: &Path,
    texture_name: &str,
    texture_bytes: &[u8],
    colour_space: Option<&str>,
) -> SceneDrawing {
    std::fs::write(folder.join(texture_name), texture_bytes).unwrap();
    let layer = folder.join("quad.usda");
    std::fs::write(&layer, a_quad_reading(texture_name, colour_space)).unwrap();
    SceneStage::open(&layer, "", &folder.join("scratch"))
        .unwrap()
        .drawing()
        .unwrap()
}

/// A 2x1 Radiance HDR image, a bright texel then a dim one.
fn a_bright_and_a_dim_radiance_hdr() -> Vec<u8> {
    let texels = vec![6.0, 0.5, 40.0, 0.25, 0.125, 1.0];
    let image =
        image::DynamicImage::ImageRgb32F(image::Rgb32FImage::from_raw(2, 1, texels).unwrap());
    let mut encoded = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut encoded), image::ImageFormat::Hdr)
        .unwrap();
    encoded
}

/// A 2x1 OpenEXR image of 32-bit float `channels`, each named and holding two samples.
fn an_openexr_of(channels: &[(&str, [f32; 2])]) -> Vec<u8> {
    use exr::prelude::{
        AnyChannel, AnyChannels, Encoding, FlatSamples, Image, Layer, LayerAttributes, SmallVec,
        WritableImage as _,
    };
    let list: SmallVec<[AnyChannel<FlatSamples>; 4]> = channels
        .iter()
        .map(|(name, samples)| AnyChannel::new(*name, FlatSamples::F32(samples.to_vec())))
        .collect();
    let image = Image::from_layer(Layer::new(
        (2, 1),
        LayerAttributes::default(),
        Encoding::FAST_LOSSLESS,
        AnyChannels::sort(list),
    ));
    let mut encoded = Vec::new();
    image
        .write()
        .to_buffered(Cursor::new(&mut encoded))
        .unwrap();
    encoded
}

/// A 2x1 OpenEXR image, a bright texel then a dim one, in R, G and B.
fn a_bright_and_a_dim_openexr() -> Vec<u8> {
    an_openexr_of(&[("R", [6.0, 0.25]), ("G", [0.5, 0.125]), ("B", [40.0, 1.0])])
}

/// The base colour's texture of the drawing's only material, as floats, and whether it is read
/// as sRGB.
fn the_base_colour_texels(drawing: &SceneDrawing) -> (Vec<f32>, bool) {
    assert!(
        drawing.unreadable_textures.is_empty(),
        "{:?}",
        drawing.unreadable_textures
    );
    let MaterialInput::Texture(base_color) = &drawing.materials[0].base_color else {
        panic!(
            "the base colour is not textured: {:?}",
            drawing.materials[0]
        );
    };
    let texture = &drawing.textures[base_color.texture];
    assert_eq!((texture.width, texture.height), (2, 1));
    let TextureTexels::Rgba16Float(halves) = &texture.texels else {
        panic!("a float image decodes to float texels: {texture:?}");
    };
    (
        halves
            .iter()
            .map(|&bits| half::f16::from_bits(bits).to_f32())
            .collect(),
        base_color.srgb,
    )
}

#[test]
fn an_openexr_texture_decodes_to_linear_floats_that_keep_values_above_one() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of_a_quad_reading(
        folder.path(),
        "bright.exr",
        &a_bright_and_a_dim_openexr(),
        None,
    );

    let (texels, srgb) = the_base_colour_texels(&drawing);
    assert_eq!(texels, [6.0, 0.5, 40.0, 1.0, 0.25, 0.125, 1.0, 1.0]);
    assert!(
        !srgb,
        "an OpenEXR texture that names no colour space is linear"
    );
}

/// Poly Haven's roughness maps are one luminance channel, `Y`.
#[test]
fn an_openexr_texture_of_one_luminance_channel_reads_it_in_red_green_and_blue() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of_a_quad_reading(
        folder.path(),
        "rough.exr",
        &an_openexr_of(&[("Y", [0.75, 2.5])]),
        None,
    );

    let (texels, _) = the_base_colour_texels(&drawing);
    assert_eq!(texels, [0.75, 0.75, 0.75, 1.0, 2.5, 2.5, 2.5, 1.0]);
}

#[test]
fn an_openexr_texture_with_no_colour_channel_it_can_read_is_named_with_its_channels() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of_a_quad_reading(
        folder.path(),
        "depth.exr",
        &an_openexr_of(&[("Z", [1.0, 2.0]), ("depth.V", [0.0, 1.0])]),
        None,
    );

    assert_eq!(drawing.unreadable_textures.len(), 1, "{drawing:?}");
    let reason = &drawing.unreadable_textures[0].reason;
    assert!(
        reason.contains("\"Z\"") && reason.contains("luminance channel Y"),
        "{reason}"
    );
}

#[test]
fn a_radiance_hdr_texture_decodes_to_linear_floats_that_keep_values_above_one() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of_a_quad_reading(
        folder.path(),
        "bright.hdr",
        &a_bright_and_a_dim_radiance_hdr(),
        None,
    );

    let (texels, srgb) = the_base_colour_texels(&drawing);
    // RGBE shares one exponent per texel, so each channel keeps eight bits of mantissa below
    // the brightest.
    for (got, want) in texels
        .iter()
        .zip([6.0, 0.5, 40.0, 1.0, 0.25, 0.125, 1.0, 1.0])
    {
        assert!((got - want).abs() <= want / 64.0, "{texels:?}");
    }
    assert!(
        !srgb,
        "a Radiance HDR texture that names no colour space is linear"
    );
}

#[test]
fn a_float_texture_a_material_says_is_srgb_is_read_as_srgb() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of_a_quad_reading(
        folder.path(),
        "bright.exr",
        &a_bright_and_a_dim_openexr(),
        Some("sRGB"),
    );

    let (_, srgb) = the_base_colour_texels(&drawing);
    assert!(srgb);
}

#[test]
fn a_texture_that_cannot_be_decoded_is_named_with_why() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = drawing_of_a_quad_reading(
        folder.path(),
        "broken.exr",
        b"v/1\x01 not an OpenEXR file",
        None,
    );

    assert!(drawing.textures.is_empty(), "{:?}", drawing.textures);
    assert_eq!(drawing.unreadable_textures.len(), 1, "{drawing:?}");
    let unreadable = &drawing.unreadable_textures[0];
    assert!(unreadable.path.ends_with("broken.exr"), "{unreadable:?}");
    assert!(
        unreadable
            .reason
            .starts_with("its image cannot be decoded: "),
        "{unreadable:?}"
    );
}
