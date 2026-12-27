// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The material extensions of a glTF file as inputs of its Preview Surface: the clearcoat, the
//! index of refraction, the specular reflection, the light the surface lets through and whether it
//! bounds a volume. What a Preview Surface has no input for is one of glTF's own, which MaterialX's
//! `gltf_pbr` draws.

use std::path::PathBuf;

use gltf::json::Value;

use super::gltf_materials::TextureRead;

/// The extension laying a second, clear reflection over a surface, which the glTF reader has no
/// type for.
const CLEARCOAT_EXTENSION: &str = "KHR_materials_clearcoat";

/// Push what the extensions of `document`'s `material` feed onto `inputs` and `textures`, whose files are `images`.
pub(super) fn read_material_extensions<'image>(
    document: &gltf::Document,
    material: &gltf::Material,
    images: &'image [PathBuf],
    inputs: &mut Vec<String>,
    textures: &mut Vec<TextureRead<'image>>,
) -> Result<(), String> {
    if let Some(ior) = material.ior() {
        inputs.push(format!("float inputs:ior = {ior}"));
    }
    read_the_clearcoat(document, material, images, inputs, textures)?;
    read_the_specular_reflection(material, images, inputs, textures)?;
    read_the_transmission(material, images, inputs, textures)
}

/// Push `input`, `factor` times the channel `output` of `texture` where there is one.
fn push_number<'image>(
    input: &'static str,
    factor: f32,
    texture: Option<(&'static str, gltf::Texture, &'static str)>,
    images: &'image [PathBuf],
    inputs: &mut Vec<String>,
    textures: &mut Vec<TextureRead<'image>>,
) -> Result<(), String> {
    match texture {
        Some((shader, texture, output)) => {
            let mut read = TextureRead::of(shader, &texture, images, "raw")?;
            read.feeds.push((input, output));
            read.scale = [factor; 4];
            textures.push(read);
        }
        None => inputs.push(format!("{input} = {factor}")),
    }
    Ok(())
}

fn read_the_clearcoat<'image>(
    document: &gltf::Document,
    material: &gltf::Material,
    images: &'image [PathBuf],
    inputs: &mut Vec<String>,
    textures: &mut Vec<TextureRead<'image>>,
) -> Result<(), String> {
    let Some(clearcoat) = material.extension_value(CLEARCOAT_EXTENSION) else {
        return Ok(());
    };
    let factor = |name: &str| number_in(clearcoat, name).unwrap_or(0.0);
    let texture = |name: &str| texture_in(document, clearcoat, name);
    push_number(
        "float inputs:clearcoat",
        factor("clearcoatFactor"),
        texture("clearcoatTexture")?.map(|texture| ("ClearcoatTexture", texture, "r")),
        images,
        inputs,
        textures,
    )?;
    push_number(
        "float inputs:clearcoatRoughness",
        factor("clearcoatRoughnessFactor"),
        texture("clearcoatRoughnessTexture")?
            .map(|texture| ("ClearcoatRoughnessTexture", texture, "g")),
        images,
        inputs,
        textures,
    )?;
    if let Some(normal) = texture("clearcoatNormalTexture")? {
        let scale = clearcoat
            .get("clearcoatNormalTexture")
            .and_then(|info| number_in(info, "scale"));
        textures.push(TextureRead::of_a_normal_map(
            "ClearcoatNormalTexture",
            &normal,
            images,
            scale.unwrap_or(1.0),
            "normal3f inputs:clearcoatNormal",
        )?);
    }
    Ok(())
}

fn read_the_specular_reflection<'image>(
    material: &gltf::Material,
    images: &'image [PathBuf],
    inputs: &mut Vec<String>,
    textures: &mut Vec<TextureRead<'image>>,
) -> Result<(), String> {
    let Some(specular) = material.specular() else {
        return Ok(());
    };
    push_number(
        "float inputs:specularFactor",
        specular.specular_factor(),
        specular
            .specular_texture()
            .map(|info| ("SpecularTexture", info.texture(), "a")),
        images,
        inputs,
        textures,
    )?;
    let [red, green, blue] = specular.specular_color_factor();
    match specular.specular_color_texture() {
        Some(info) => {
            let mut read =
                TextureRead::of("SpecularColorTexture", &info.texture(), images, "sRGB")?;
            read.feeds
                .push(("color3f inputs:specularColorFactor", "rgb"));
            read.scale = [red, green, blue, 1.0];
            textures.push(read);
        }
        None => inputs.push(format!(
            "color3f inputs:specularColorFactor = ({red}, {green}, {blue})"
        )),
    }
    Ok(())
}

/// Whether `material` transmits light.
pub(super) fn transmits_light(material: &gltf::Material) -> bool {
    material
        .transmission()
        .is_some_and(|transmission| transmission.transmission_factor() > 0.0)
}

/// The light `material` lets through, as the opacity of a Preview Surface that keeps its
/// reflection, the share that does not pass, and how thick the volume it bounds is.
fn read_the_transmission<'image>(
    material: &gltf::Material,
    images: &'image [PathBuf],
    inputs: &mut Vec<String>,
    textures: &mut Vec<TextureRead<'image>>,
) -> Result<(), String> {
    let Some(transmission) = material
        .transmission()
        .filter(|_| transmits_light(material))
    else {
        return Ok(());
    };
    let thickness = material
        .volume()
        .map_or(0.0, |volume| volume.thickness_factor());
    inputs.push(format!("float inputs:thickness = {thickness}"));
    // Glass reflects as the whole surface it is, wherever an image says how much it lets through.
    inputs.push("token inputs:opacityMode = \"transparent\"".to_owned());
    let factor = transmission.transmission_factor();
    match transmission.transmission_texture() {
        Some(info) => {
            let mut opacity = TextureRead::of("OpacityTexture", &info.texture(), images, "raw")?;
            opacity.feeds.push(("float inputs:opacity", "r"));
            opacity.scale = [-factor; 4];
            opacity.bias = Some([1.0; 4]);
            textures.push(opacity);
        }
        None => inputs.push(format!("float inputs:opacity = {}", 1.0 - factor)),
    }
    Ok(())
}

/// The number `name` holds in the extension `holder`.
fn number_in(holder: &Value, name: &str) -> Option<f32> {
    holder
        .get(name)
        .and_then(Value::as_f64)
        .map(|number| number as f32)
}

/// The texture of `document` that the texture info `name` of the extension `holder` names by its
/// index, or `None` where there is no such info.
fn texture_in<'document>(
    document: &'document gltf::Document,
    holder: &Value,
    name: &str,
) -> Result<Option<gltf::Texture<'document>>, String> {
    let Some(info) = holder.get(name) else {
        return Ok(None);
    };
    info.get("index")
        .and_then(Value::as_u64)
        .and_then(|index| document.textures().nth(usize::try_from(index).ok()?))
        .map(Some)
        .ok_or_else(|| {
            format!("the {name} of its {CLEARCOAT_EXTENSION} names a texture the file lacks")
        })
}
