// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF file's metallic-roughness materials as USD Preview Surface materials, and its images
//! as files a texture reads.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use base64::Engine as _;

use super::{GLTF_SCENE_ROOT_PRIM, UsdaLayer, quoted};

/// The scope every glTF material is placed under, beside the scene's nodes.
pub const GLTF_MATERIALS_SCOPE: &str = "Materials";

/// The folder in the scratch folder a glTF file's embedded images are written into.
const GLTF_IMAGES_FOLDER: &str = "gltf-images";

/// The material a primitive without one is bound to: glTF's default, white, fully rough and
/// not metallic.
const GLTF_DEFAULT_MATERIAL_PRIM: &str = "DefaultMaterial";

/// The path of the material prim a primitive binds, by its glTF material index, or the
/// default material's for a primitive with none.
pub fn material_prim_path(index: Option<usize>) -> String {
    let name = match index {
        Some(index) => format!("Material_{index}"),
        None => GLTF_DEFAULT_MATERIAL_PRIM.to_owned(),
    };
    format!("/{GLTF_SCENE_ROOT_PRIM}/{GLTF_MATERIALS_SCOPE}/{name}")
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
            std::fs::create_dir_all(&folder).map_err(|failure| {
                format!(
                    "its images could not be written into {}: {failure}",
                    folder.display()
                )
            })?;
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

/// One texture a Preview Surface input reads: the shader's name, its file, which of its
/// outputs the input connects to, and what it scales the texture's values by.
struct TextureRead<'image> {
    shader: &'static str,
    file: &'image Path,
    output: &'static str,
    output_type: &'static str,
    scale: [f32; 4],
    source_color_space: &'static str,
}

impl UsdaLayer {
    /// Every material of `document`, and the default one, as Preview Surface materials under
    /// the materials scope, at `depth`.
    pub(super) fn write_materials(
        &mut self,
        document: &gltf::Document,
        images: &[PathBuf],
        depth: usize,
    ) -> Result<(), String> {
        self.prim("Scope", GLTF_MATERIALS_SCOPE, depth, |layer| {
            for material in document.materials() {
                layer.write_material(&material, images, depth + 1)?;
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
        let path = material_prim_path(None);
        self.prim("Material", GLTF_DEFAULT_MATERIAL_PRIM, depth, |layer| {
            let inner = depth + 1;
            layer.line(
                inner,
                format_args!(
                    "token outputs:surface.connect = <{path}/PreviewSurface.outputs:surface>"
                ),
            );
            layer.prim("Shader", "PreviewSurface", inner, |layer| {
                let body = inner + 1;
                layer.line(body, "uniform token info:id = \"UsdPreviewSurface\"");
                layer.line(body, "color3f inputs:diffuseColor = (1, 1, 1)");
                layer.line(body, "float inputs:metallic = 1");
                layer.line(body, "float inputs:roughness = 1");
                layer.line(body, "token outputs:surface");
                Ok(())
            })
        })
    }

    fn write_material(
        &mut self,
        material: &gltf::Material,
        images: &[PathBuf],
        depth: usize,
    ) -> Result<(), String> {
        let path = material_prim_path(material.index());
        let name = path.rsplit('/').next().unwrap_or_default().to_owned();
        let image_of = |texture: gltf::texture::Texture| -> Result<&Path, String> {
            images
                .get(texture.source().index())
                .map(PathBuf::as_path)
                .ok_or_else(|| {
                    format!(
                        "a texture names image {}, which it lacks",
                        texture.source().index()
                    )
                })
        };
        let pbr = material.pbr_metallic_roughness();
        let [red, green, blue, alpha] = pbr.base_color_factor();
        let metallic = pbr.metallic_factor();
        let roughness = pbr.roughness_factor();
        let [emissive_red, emissive_green, emissive_blue] = material.emissive_factor();
        let mut inputs: Vec<String> = Vec::new();
        let mut textures: Vec<TextureRead> = Vec::new();
        let surface = format!("{path}/PreviewSurface");
        match pbr.base_color_texture() {
            Some(info) => {
                let file = image_of(info.texture())?;
                textures.push(TextureRead {
                    shader: "BaseColorTexture",
                    file,
                    output: "rgb",
                    output_type: "float3",
                    scale: [red, green, blue, alpha],
                    source_color_space: "sRGB",
                });
                inputs.push(format!(
                    "color3f inputs:diffuseColor.connect = <{path}/BaseColorTexture.outputs:rgb>"
                ));
                if material.alpha_mode() != gltf::material::AlphaMode::Opaque {
                    inputs.push(format!(
                        "float inputs:opacity.connect = <{path}/BaseColorTexture.outputs:a>"
                    ));
                }
            }
            None => {
                inputs.push(format!(
                    "color3f inputs:diffuseColor = ({red}, {green}, {blue})"
                ));
                inputs.push(format!("float inputs:opacity = {alpha}"));
            }
        }
        if material.alpha_mode() == gltf::material::AlphaMode::Mask {
            let cutoff = material.alpha_cutoff().unwrap_or(0.5);
            inputs.push(format!("float inputs:opacityThreshold = {cutoff}"));
        }
        match pbr.metallic_roughness_texture() {
            Some(info) => {
                let file = image_of(info.texture())?;
                // glTF keeps roughness in the green channel and metalness in the blue.
                textures.push(TextureRead {
                    shader: "MetallicTexture",
                    file,
                    output: "b",
                    output_type: "float",
                    scale: [metallic; 4],
                    source_color_space: "raw",
                });
                textures.push(TextureRead {
                    shader: "RoughnessTexture",
                    file,
                    output: "g",
                    output_type: "float",
                    scale: [roughness; 4],
                    source_color_space: "raw",
                });
                inputs.push(format!(
                    "float inputs:metallic.connect = <{path}/MetallicTexture.outputs:b>"
                ));
                inputs.push(format!(
                    "float inputs:roughness.connect = <{path}/RoughnessTexture.outputs:g>"
                ));
            }
            None => {
                inputs.push(format!("float inputs:metallic = {metallic}"));
                inputs.push(format!("float inputs:roughness = {roughness}"));
            }
        }
        if let Some(normal) = material.normal_texture() {
            let file = image_of(normal.texture())?;
            textures.push(TextureRead {
                shader: "NormalTexture",
                file,
                output: "rgb",
                output_type: "float3",
                // Preview Surface reads a normal map in -1..1, so the texture scales 0..1 by
                // two and the bias below moves it down by one.
                scale: [2.0 * normal.scale(), 2.0 * normal.scale(), 2.0, 1.0],
                source_color_space: "raw",
            });
            inputs.push(format!(
                "normal3f inputs:normal.connect = <{path}/NormalTexture.outputs:rgb>"
            ));
        }
        match material.emissive_texture() {
            Some(info) => {
                let file = image_of(info.texture())?;
                textures.push(TextureRead {
                    shader: "EmissiveTexture",
                    file,
                    output: "rgb",
                    output_type: "float3",
                    scale: [emissive_red, emissive_green, emissive_blue, 1.0],
                    source_color_space: "sRGB",
                });
                inputs.push(format!(
                    "color3f inputs:emissiveColor.connect = <{path}/EmissiveTexture.outputs:rgb>"
                ));
            }
            None => inputs.push(format!(
                "color3f inputs:emissiveColor = ({emissive_red}, {emissive_green}, {emissive_blue})"
            )),
        }
        if let Some(occlusion) = material.occlusion_texture() {
            let file = image_of(occlusion.texture())?;
            textures.push(TextureRead {
                shader: "OcclusionTexture",
                file,
                output: "r",
                output_type: "float",
                scale: [occlusion.strength(); 4],
                source_color_space: "raw",
            });
            inputs.push(format!(
                "float inputs:occlusion.connect = <{path}/OcclusionTexture.outputs:r>"
            ));
        }
        self.prim("Material", &name, depth, |layer| {
            let inner = depth + 1;
            layer.line(
                inner,
                format_args!("token outputs:surface.connect = <{surface}.outputs:surface>"),
            );
            layer.prim("Shader", "PreviewSurface", inner, |layer| {
                let body = inner + 1;
                layer.line(body, "uniform token info:id = \"UsdPreviewSurface\"");
                inputs.iter().for_each(|input| layer.line(body, input));
                layer.line(body, "token outputs:surface");
                Ok(())
            })?;
            if !textures.is_empty() {
                layer.prim("Shader", "StReader", inner, |layer| {
                    let body = inner + 1;
                    layer.line(body, "uniform token info:id = \"UsdPrimvarReader_float2\"");
                    layer.line(body, "string inputs:varname = \"st\"");
                    layer.line(body, "float2 outputs:result");
                    Ok(())
                })?;
            }
            for texture in &textures {
                layer.write_texture_read(&path, texture, inner)?;
            }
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
        self.prim("Shader", texture.shader, depth, |layer| {
            let body = depth + 1;
            let [r, g, b, a] = texture.scale;
            layer.line(body, "uniform token info:id = \"UsdUVTexture\"");
            layer.line(body, format_args!("asset inputs:file = @{file}@"));
            layer.line(
                body,
                format_args!(
                    "float2 inputs:st.connect = <{material_path}/StReader.outputs:result>"
                ),
            );
            layer.line(
                body,
                format_args!("float4 inputs:scale = ({r}, {g}, {b}, {a})"),
            );
            if texture.shader == "NormalTexture" {
                layer.line(body, "float4 inputs:bias = (-1, -1, -1, 0)");
            }
            layer.line(
                body,
                format_args!(
                    "token inputs:sourceColorSpace = \"{}\"",
                    texture.source_color_space
                ),
            );
            layer.line(body, "token inputs:wrapS = \"repeat\"");
            layer.line(body, "token inputs:wrapT = \"repeat\"");
            let mut output = String::new();
            let _ = write!(output, "{} outputs:{}", texture.output_type, texture.output);
            layer.line(body, output);
            Ok(())
        })
    }
}
