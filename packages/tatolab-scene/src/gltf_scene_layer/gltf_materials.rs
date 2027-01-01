// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF file's metallic-roughness materials as USD Preview Surface materials, and its images
//! as files a texture reads.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use base64::Engine as _;

use super::gltf_material_extensions::{read_material_extensions, transmits_light};
use super::gltf_texture_placement::{
    GltfTexturePlacement, PlacedTexture, UsdPlacement, primvar_of_the_set,
};
use super::{GLTF_SCENE_ROOT_PRIM, UsdaLayer, quoted};
use crate::scene_drawing::{TRANSLATED_FROM, TRANSLATED_FROM_GLTF};

/// The scope every glTF material is placed under, beside the scene's nodes.
pub const GLTF_MATERIALS_SCOPE: &str = "Materials";

/// The folder in the scratch folder a glTF file's embedded images are written into.
const GLTF_IMAGES_FOLDER: &str = "gltf-images";

/// The material a primitive without one is bound to: glTF's default, as
/// `write_the_default_material` writes it.
const GLTF_DEFAULT_MATERIAL_PRIM: &str = "DefaultMaterial";

/// The name of the material prim of glTF material `index`, or of the default material for a
/// primitive with none.
fn material_prim_name(index: Option<usize>) -> String {
    match index {
        Some(index) => format!("Material_{index}"),
        None => GLTF_DEFAULT_MATERIAL_PRIM.to_owned(),
    }
}

/// The path of the material prim a primitive binds, by its glTF material index, or the
/// default material's for a primitive with none.
pub fn material_prim_path(index: Option<usize>) -> String {
    format!(
        "/{GLTF_SCENE_ROOT_PRIM}/{GLTF_MATERIALS_SCOPE}/{}",
        material_prim_name(index)
    )
}

/// The file each glTF image is read from, by image index: an image beside the `.gltf` where it
/// names one, else its bytes written into the scratch folder.
pub fn image_files(
    document: &gltf::Document,
    buffers: &[Cow<'_, [u8]>],
    gltf_path: &Path,
    scratch_folder: &Path,
) -> Result<Vec<PathBuf>, String> {
    let folder = scratch_folder.join(GLTF_IMAGES_FOLDER);
    let mut folder_made = false;
    document
        .images()
        .map(|image| {
            let (bytes, mime_type): (Cow<'_, [u8]>, Option<&str>) = match image.source() {
                gltf::image::Source::View { view, mime_type } => {
                    let buffer = buffers.get(view.buffer().index()).ok_or_else(|| {
                        format!("image {} names a buffer it does not have", image.index())
                    })?;
                    let bytes = buffer
                        .get(view.offset()..view.offset() + view.length())
                        .ok_or_else(|| {
                            format!("image {}'s bytes run past its buffer", image.index())
                        })?;
                    (Cow::Borrowed(bytes), Some(mime_type))
                }
                gltf::image::Source::Uri { uri, mime_type } => match uri.strip_prefix("data:") {
                    Some(data) => {
                        let (header, encoded) = data.split_once(";base64,").ok_or_else(|| {
                            format!("an image's data URI is not base64: {}", quoted(uri))
                        })?;
                        let bytes = base64::engine::general_purpose::STANDARD
                            .decode(encoded)
                            .map_err(|failure| {
                                format!("an image's data URI does not decode: {failure}")
                            })?;
                        (Cow::Owned(bytes), mime_type.or(Some(header)))
                    }
                    None => {
                        let beside = gltf_path
                            .parent()
                            .unwrap_or(Path::new("."))
                            .join(urlencoded_path_decoded(uri));
                        return Ok(beside);
                    }
                },
            };
            let extension = match mime_type {
                Some("image/jpeg") => "jpg",
                _ => "png",
            };
            if !folder_made {
                std::fs::create_dir_all(&folder).map_err(|failure| {
                    format!(
                        "its images could not be written into {}: {failure}",
                        folder.display()
                    )
                })?;
                folder_made = true;
            }
            let path = folder.join(format!("image_{}.{extension}", image.index()));
            std::fs::write(&path, &bytes).map_err(|failure| {
                format!(
                    "its image {} could not be written: {failure}",
                    path.display()
                )
            })?;
            Ok(path)
        })
        .collect()
}

/// A relative URI with its `%XX` escapes decoded, as a glTF file names a file beside it.
fn urlencoded_path_decoded(uri: &str) -> String {
    let bytes = uri.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(byte) = uri
                .get(index + 1..index + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            decoded.push(byte);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// The input holding the light a surface gives off.
const EMISSIVE_COLOR: &str = "color3f inputs:emissiveColor";

/// One texture a material reads: the shader's name, its file, each Preview Surface input it
/// feeds with the output that feeds it, and the scale and bias its values go through,
/// `value * scale + bias`.
pub(super) struct TextureRead<'image> {
    pub(super) shader: &'static str,
    file: &'image Path,
    /// Each input it feeds, as `<type> inputs:<name>`, and the output that feeds it.
    pub(super) feeds: Vec<(&'static str, &'static str)>,
    pub(super) scale: [f32; 4],
    pub(super) bias: Option<[f32; 4]>,
    source_color_space: &'static str,
    /// How it repeats past its edges across and down, as `UsdUVTexture`'s `wrapS` and `wrapT`.
    wrap: [&'static str; 2],
    /// Which of the mesh's sets of texture coordinates it is read at, and how they are placed.
    set: u32,
    placement: Option<GltfTexturePlacement>,
}

impl<'image> TextureRead<'image> {
    /// The read `shader` of the glTF texture `placed`, whose image is a file of `images`, feeding
    /// nothing yet and scaling nothing.
    pub(super) fn of(
        shader: &'static str,
        placed: &PlacedTexture,
        images: &'image [PathBuf],
        source_color_space: &'static str,
    ) -> Result<Self, String> {
        let image = placed.texture.source().index();
        let file = images
            .get(image)
            .ok_or_else(|| format!("a texture names image {image}, which it lacks"))?;
        let sampler = placed.texture.sampler();
        Ok(Self {
            shader,
            file,
            feeds: Vec::new(),
            scale: [1.0; 4],
            bias: None,
            source_color_space,
            wrap: [wrap_mode(sampler.wrap_s()), wrap_mode(sampler.wrap_t())],
            set: placed.set,
            placement: placed.placement,
        })
    }

    /// The read of a normal map scaled by `scale`, feeding `input`. glTF's normal is
    /// `(texel * 2 - 1) * (scale, scale, 1)`, and Preview Surface reads it in -1..1 after the
    /// texture's scale and bias.
    pub(super) fn of_a_normal_map(
        shader: &'static str,
        placed: &PlacedTexture,
        images: &'image [PathBuf],
        scale: f32,
        input: &'static str,
    ) -> Result<Self, String> {
        let mut read = Self::of(shader, placed, images, "raw")?;
        read.feeds.push((input, "rgb"));
        read.scale = [2.0 * scale, 2.0 * scale, 2.0, 1.0];
        read.bias = Some([-scale, -scale, -1.0, 0.0]);
        Ok(read)
    }

    /// The value an input fed by `output` has where the texture is not read: that of a white one,
    /// as glTF reads none. `None` for a normal map's, which then turns no normal, and for a light's,
    /// which would shine from the whole surface rather than where its image says.
    fn value_unread(&self, input: &str, output: &str) -> Option<String> {
        if input.starts_with("normal3f") || input == EMISSIVE_COLOR {
            return None;
        }
        let bias = self.bias.unwrap_or_default();
        let [r, g, b, a]: [f32; 4] = std::array::from_fn(|index| self.scale[index] + bias[index]);
        Some(match output {
            "rgb" => format!("({r}, {g}, {b})"),
            "r" => r.to_string(),
            "g" => g.to_string(),
            "b" => b.to_string(),
            _ => a.to_string(),
        })
    }
}

/// A glTF sampler's wrapping mode as `UsdUVTexture`'s.
fn wrap_mode(mode: gltf::texture::WrappingMode) -> &'static str {
    match mode {
        gltf::texture::WrappingMode::ClampToEdge => "clamp",
        gltf::texture::WrappingMode::MirroredRepeat => "mirror",
        gltf::texture::WrappingMode::Repeat => "repeat",
    }
}

/// The name of the prim reading a mesh's texture coordinates `set`: `StReader` for the first.
fn reader_of_the_set(set: u32) -> String {
    match set {
        0 => "StReader".to_owned(),
        _ => format!("St{set}Reader"),
    }
}

/// A texture output's type: three channels for `rgb`, one for any single channel.
fn output_type(output: &str) -> &'static str {
    if output == "rgb" { "float3" } else { "float" }
}

/// A glTF material as its Preview Surface holds it: the inputs with a value, and the textures that
/// feed the rest.
pub(super) struct ReadMaterial<'image> {
    index: Option<usize>,
    inputs: Vec<String>,
    textures: Vec<TextureRead<'image>>,
}

impl ReadMaterial<'_> {
    /// The mesh's sets of texture coordinates its textures are read at.
    pub(super) fn coordinate_sets(&self) -> BTreeSet<u32> {
        self.textures.iter().map(|texture| texture.set).collect()
    }
}

/// Every material of `document`, in its order, each texture's image a file of `images`.
pub(super) fn read_materials<'image>(
    document: &gltf::Document,
    images: &'image [PathBuf],
) -> Result<Vec<ReadMaterial<'image>>, String> {
    document
        .materials()
        .map(|material| read_material(document, &material, images))
        .collect()
}

/// `material` of `document`, each texture's image a file of `images`.
fn read_material<'image>(
    document: &gltf::Document,
    material: &gltf::Material,
    images: &'image [PathBuf],
) -> Result<ReadMaterial<'image>, String> {
    use gltf::material::AlphaMode;
    let pbr = material.pbr_metallic_roughness();
    let [red, green, blue, alpha] = pbr.base_color_factor();
    let metallic = pbr.metallic_factor();
    let roughness = pbr.roughness_factor();
    let strength = material.emissive_strength().unwrap_or(1.0);
    let [emissive_red, emissive_green, emissive_blue] =
        material.emissive_factor().map(|factor| factor * strength);
    // glTF ignores an opaque material's alpha.
    let blends_or_cuts = material.alpha_mode() != AlphaMode::Opaque;
    // Where light passes through the surface, its opacity is the share that does not, and its
    // alpha an input of its own.
    let transmits = transmits_light(material);
    let [alpha_input, cutoff_input] = if transmits {
        ["float inputs:alpha", "float inputs:alphaCutoff"]
    } else {
        ["float inputs:opacity", "float inputs:opacityThreshold"]
    };
    let mut inputs: Vec<String> = Vec::new();
    let mut textures: Vec<TextureRead> = Vec::new();
    match pbr.base_color_texture() {
        Some(info) => {
            let placed = PlacedTexture::of_the_info(&info);
            let mut read = TextureRead::of("BaseColorTexture", &placed, images, "sRGB")?;
            read.feeds.push(("color3f inputs:diffuseColor", "rgb"));
            if blends_or_cuts {
                read.feeds.push((alpha_input, "a"));
            }
            read.scale = [red, green, blue, alpha];
            textures.push(read);
        }
        None => {
            inputs.push(format!(
                "color3f inputs:diffuseColor = ({red}, {green}, {blue})"
            ));
            if blends_or_cuts {
                inputs.push(format!("{alpha_input} = {alpha}"));
            }
        }
    }
    match material.alpha_mode() {
        AlphaMode::Mask => {
            let cutoff = material.alpha_cutoff().unwrap_or(0.5);
            inputs.push(format!("{cutoff_input} = {cutoff}"));
        }
        // glTF's blend lays the whole surface, its reflection too, over what is behind it
        // by its alpha.
        AlphaMode::Blend if transmits => {}
        AlphaMode::Blend => inputs.push("token inputs:opacityMode = \"presence\"".to_owned()),
        AlphaMode::Opaque => {}
    }
    match pbr.metallic_roughness_texture() {
        Some(info) => {
            // glTF keeps roughness in the green channel and metalness in the blue.
            let placed = PlacedTexture::of_the_info(&info);
            let mut metallic_read = TextureRead::of("MetallicTexture", &placed, images, "raw")?;
            metallic_read.feeds.push(("float inputs:metallic", "b"));
            metallic_read.scale = [metallic; 4];
            let mut roughness_read = TextureRead::of("RoughnessTexture", &placed, images, "raw")?;
            roughness_read.feeds.push(("float inputs:roughness", "g"));
            roughness_read.scale = [roughness; 4];
            textures.extend([metallic_read, roughness_read]);
        }
        None => {
            inputs.push(format!("float inputs:metallic = {metallic}"));
            inputs.push(format!("float inputs:roughness = {roughness}"));
        }
    }
    if let Some(normal) = material.normal_texture() {
        let read = TextureRead::of_a_normal_map(
            "NormalTexture",
            &PlacedTexture::of_the_normal_map(&normal)?,
            images,
            normal.scale(),
            "normal3f inputs:normal",
        )?;
        textures.push(read);
    }
    match material.emissive_texture() {
        Some(info) => {
            let placed = PlacedTexture::of_the_info(&info);
            let mut read = TextureRead::of("EmissiveTexture", &placed, images, "sRGB")?;
            read.feeds.push((EMISSIVE_COLOR, "rgb"));
            read.scale = [emissive_red, emissive_green, emissive_blue, 1.0];
            textures.push(read);
        }
        None => inputs.push(format!(
            "{EMISSIVE_COLOR} = ({emissive_red}, {emissive_green}, {emissive_blue})"
        )),
    }
    if let Some(occlusion) = material.occlusion_texture() {
        // glTF's occlusion is `1 + strength * (texel - 1)`.
        let strength = occlusion.strength();
        let placed = PlacedTexture::of_the_occlusion_map(&occlusion)?;
        let mut read = TextureRead::of("OcclusionTexture", &placed, images, "raw")?;
        read.feeds.push(("float inputs:occlusion", "r"));
        read.scale = [strength; 4];
        read.bias = Some([1.0 - strength, 1.0 - strength, 1.0 - strength, 0.0]);
        textures.push(read);
    }
    read_material_extensions(document, material, images, &mut inputs, &mut textures)?;
    Ok(ReadMaterial {
        index: material.index(),
        inputs,
        textures,
    })
}

impl UsdaLayer {
    /// Each of `materials`, and the default one, as Preview Surface materials under the materials
    /// scope, at `depth`.
    pub(super) fn write_materials(
        &mut self,
        materials: &[ReadMaterial],
        depth: usize,
    ) -> Result<(), String> {
        self.prim("Scope", GLTF_MATERIALS_SCOPE, depth, |layer| {
            for material in materials {
                layer.write_preview_surface_material(material, depth + 1)?;
            }
            if layer.binds_the_default_material {
                layer.write_the_default_material(depth + 1)?;
            }
            Ok(())
        })
    }

    /// glTF's default material, which a primitive without one has: white, fully metallic and
    /// fully rough, as glTF's factors default.
    fn write_the_default_material(&mut self, depth: usize) -> Result<(), String> {
        let material = ReadMaterial {
            index: None,
            inputs: vec![
                "color3f inputs:diffuseColor = (1, 1, 1)".to_owned(),
                "float inputs:metallic = 1".to_owned(),
                "float inputs:roughness = 1".to_owned(),
            ],
            textures: Vec::new(),
        };
        self.write_preview_surface_material(&material, depth)
    }

    /// The material prim of `material` at `depth`, marked translated from glTF: a Preview Surface
    /// with its inputs and an input connected to each texture's output it feeds, holding the value
    /// it has where that is not read, then a primvar reader for each set of texture coordinates it
    /// reads, and the texture reads.
    fn write_preview_surface_material(
        &mut self,
        material: &ReadMaterial,
        depth: usize,
    ) -> Result<(), String> {
        let ReadMaterial {
            index,
            inputs,
            textures,
        } = material;
        let index = *index;
        let path = material_prim_path(index);
        self.prim("Material", &material_prim_name(index), depth, |layer| {
            let inner = depth + 1;
            layer.line(
                inner,
                format_args!(
                    "token outputs:surface.connect = <{path}/PreviewSurface.outputs:surface>"
                ),
            );
            layer.line(
                inner,
                format_args!("custom token {TRANSLATED_FROM} = \"{TRANSLATED_FROM_GLTF}\""),
            );
            layer.prim("Shader", "PreviewSurface", inner, |layer| {
                let body = inner + 1;
                layer.line(body, "uniform token info:id = \"UsdPreviewSurface\"");
                inputs.iter().for_each(|input| layer.line(body, input));
                for texture in textures {
                    for (input, output) in &texture.feeds {
                        if let Some(value) = texture.value_unread(input, output) {
                            layer.line(body, format_args!("{input} = {value}"));
                        }
                        layer.line(
                            body,
                            format_args!(
                                "{input}.connect = <{path}/{}.outputs:{output}>",
                                texture.shader
                            ),
                        );
                    }
                }
                layer.line(body, "token outputs:surface");
                Ok(())
            })?;
            for set in material.coordinate_sets() {
                layer.prim("Shader", &reader_of_the_set(set), inner, |layer| {
                    let body = inner + 1;
                    let primvar = primvar_of_the_set(set);
                    layer.line(body, "uniform token info:id = \"UsdPrimvarReader_float2\"");
                    layer.line(body, format_args!("string inputs:varname = \"{primvar}\""));
                    layer.line(body, "float2 outputs:result");
                    Ok(())
                })?;
            }
            for texture in textures {
                layer.write_texture_read(&path, texture, inner)?;
            }
            Ok(())
        })
    }

    /// The `UsdTransform2d` prim `name`, placing the texture coordinates the prim at `read_at`
    /// reads as `placement` says.
    fn write_texture_placement(
        &mut self,
        name: &str,
        read_at: &str,
        placement: UsdPlacement,
        depth: usize,
    ) -> Result<(), String> {
        let UsdPlacement {
            degrees,
            scale: [across, up],
            translation: [along, over],
        } = placement;
        self.prim("Shader", name, depth, |layer| {
            let body = depth + 1;
            layer.line(body, "uniform token info:id = \"UsdTransform2d\"");
            layer.line(
                body,
                format_args!("float2 inputs:in.connect = <{read_at}.outputs:result>"),
            );
            layer.line(body, format_args!("float inputs:rotation = {degrees}"));
            layer.line(body, format_args!("float2 inputs:scale = ({across}, {up})"));
            layer.line(
                body,
                format_args!("float2 inputs:translation = ({along}, {over})"),
            );
            layer.line(body, "float2 outputs:result");
            Ok(())
        })
    }

    fn write_texture_read(
        &mut self,
        material_path: &str,
        texture: &TextureRead,
        depth: usize,
    ) -> Result<(), String> {
        let file = texture.file.to_str().ok_or_else(|| {
            format!(
                "the image {} has a path that is not UTF-8",
                texture.file.display()
            )
        })?;
        if file.contains('@') {
            return Err(format!(
                "the image {file} has an `@` in its path, which USD cannot name"
            ));
        }
        let read_at = format!("{material_path}/{}", reader_of_the_set(texture.set));
        let placed_at = match texture.placement {
            Some(placement) => {
                let placed_by = format!("{}Placement", texture.shader);
                self.write_texture_placement(&placed_by, &read_at, placement.in_usd(), depth)?;
                format!("{material_path}/{placed_by}")
            }
            None => read_at,
        };
        self.prim("Shader", texture.shader, depth, |layer| {
            let body = depth + 1;
            let [r, g, b, a] = texture.scale;
            let [wrap_across, wrap_down] = texture.wrap;
            layer.line(body, "uniform token info:id = \"UsdUVTexture\"");
            layer.line(body, format_args!("asset inputs:file = @{file}@"));
            layer.line(
                body,
                format_args!("float2 inputs:st.connect = <{placed_at}.outputs:result>"),
            );
            layer.line(
                body,
                format_args!("float4 inputs:scale = ({r}, {g}, {b}, {a})"),
            );
            if let Some([r, g, b, a]) = texture.bias {
                layer.line(
                    body,
                    format_args!("float4 inputs:bias = ({r}, {g}, {b}, {a})"),
                );
            }
            layer.line(
                body,
                format_args!(
                    "token inputs:sourceColorSpace = \"{}\"",
                    texture.source_color_space
                ),
            );
            layer.line(body, format_args!("token inputs:wrapS = \"{wrap_across}\""));
            layer.line(body, format_args!("token inputs:wrapT = \"{wrap_down}\""));
            let mut declared: Vec<&str> = Vec::new();
            for (_, output) in &texture.feeds {
                if !declared.contains(output) {
                    declared.push(output);
                    layer.line(
                        body,
                        format_args!("{} outputs:{output}", output_type(output)),
                    );
                }
            }
            Ok(())
        })
    }
}
