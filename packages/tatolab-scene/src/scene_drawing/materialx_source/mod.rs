// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A material's MaterialX source, as USD names one in its `mtlx` render context: the material's
//! `outputs:mtlx:surface` connects to a shader whose `info:mtlx:sourceAsset` is a `.mtlx`
//! document, and whose `info:mtlx:sourceAsset:subIdentifier` names the material in it. The
//! material's universal `outputs:surface` stays what every other renderer, and this one where
//! the document's shader cannot be made, draws it with.
//!
//! The images the document reads are decoded with the stage's other textures, so a MaterialX
//! shader binds the same uploads as every other material.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use openusd::{sdf, tf, usd};

use super::{
    DecodedTextures, DrawnTexture, MaterialInput, SurfaceHeights, TextureChannel,
    TextureCoordinatesRead, TextureRead, UnreadableTexture,
};
use crate::scene_refusal::SceneRefusal;

mod document;
mod given_values;

pub use given_values::{GivenMaterialXValue, attribute_giving, given_values};

use document::{DocumentImageRead, DocumentRoughness, MaterialXDocument};

/// What a material's MaterialX source draws with.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnMaterialX {
    /// The `.mtlx` document, as the stage resolves it.
    pub document: String,
    /// The material of the document it draws, or `None` for its first.
    pub material: Option<String>,
    /// Every image the document reads that decodes, by the file as the document names it,
    /// its `fileprefix` before it, and the index of its texture in the stage's textures.
    pub images: Vec<MaterialXImage>,
    /// The roughness its surface reflects by, which the depth pass hands the reflections of the
    /// scene; `None` where the document computes it in a way the drawing doesn't follow.
    pub reflected_roughness: Option<MaterialInput<f32>>,
    /// The height map the document's `displacement` reads; `None` where it has none, or makes its
    /// heights in a way the drawing doesn't follow.
    pub heights: Option<SurfaceHeights>,
    /// Each value the stage gives an input of the document, over the document's own.
    pub given: Vec<GivenMaterialXValue>,
}

/// The document a material's `mtlx` render context names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterialXSource {
    /// The `.mtlx` document, as the stage resolves it.
    pub document: String,
    /// The material of the document it draws, or `None` for its first.
    pub material: Option<String>,
}

/// The document `material`'s `mtlx` render context names, or `None` where it names none.
pub fn materialx_source_of(
    stage: &usd::Stage,
    material: &usd::Prim,
) -> Result<Option<MaterialXSource>, SceneRefusal> {
    let Some((shader_path, _)) =
        super::drawn_materials::connection_source(&material.attribute("outputs:mtlx:surface"))
    else {
        return Ok(None);
    };
    let shader = stage.prim(shader_path).map_err(SceneRefusal::stage)?;
    let Some(source) = shader
        .attribute("info:mtlx:sourceAsset")
        .get::<sdf::AssetPath>()
        .ok()
        .flatten()
    else {
        return Ok(None);
    };
    Ok(Some(MaterialXSource {
        document: super::drawn_materials::resolved_asset_path(&source),
        material: shader
            .attribute("info:mtlx:sourceAsset:subIdentifier")
            .get::<tf::Token>()
            .ok()
            .flatten()
            .filter(|name| !name.as_str().is_empty())
            .map(|name| name.as_str().to_owned()),
    }))
}

/// One image a MaterialX document reads.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialXImage {
    /// The file as MaterialX reads it: the `fileprefix` in force, then the input's value.
    pub file: String,
    /// The index of its texture in the stage's textures.
    pub texture: usize,
}

/// The MaterialX source of the material at `material_path`, or `None` for a material whose
/// `mtlx` render context names none. Each image the document reads is decoded into `textures`
/// once; one that cannot be is recorded in `unreadable_textures` and left out of the images, so
/// the material keeps the color pass's shading, as does a document that does not read.
pub fn drawn_materialx(
    stage: &usd::Stage,
    material_path: &str,
    textures: &mut Vec<DrawnTexture>,
    textures_by_path: &mut HashMap<String, usize>,
    decoded: &mut DecodedTextures,
    unreadable_textures: &mut Vec<UnreadableTexture>,
) -> Result<Option<DrawnMaterialX>, SceneRefusal> {
    let Ok(path) = sdf::Path::new(material_path) else {
        return Ok(None);
    };
    let material = stage.prim(path).map_err(SceneRefusal::stage)?;
    let Some(MaterialXSource {
        document,
        material: material_name,
    }) = materialx_source_of(stage, &material)?
    else {
        return Ok(None);
    };
    let given = given_values(&material)?;
    let mut images = Vec::new();
    let mut reflected_roughness = None;
    let mut heights = None;
    let document_path = Path::new(&document);
    match MaterialXDocument::read(document_path) {
        Ok(mut read) => {
            for value in &given {
                read.give(value);
            }
            let folder = document_path.parent().unwrap_or(Path::new(""));
            for file in read.image_files() {
                let resolved = without_steps_back(&folder.join(&file));
                if let Some(texture) = super::drawn_materials::texture_index(
                    &resolved,
                    textures,
                    textures_by_path,
                    decoded,
                    unreadable_textures,
                ) {
                    images.push(MaterialXImage { file, texture });
                }
            }
            reflected_roughness = match read.reflected_roughness(material_name.as_deref()) {
                Some(DocumentRoughness::Value(roughness)) => Some(MaterialInput::Value(roughness)),
                Some(DocumentRoughness::Image(image)) => roughness_read(&image, &images, textures),
                None => None,
            };
            heights = read.heights(material_name.as_deref()).and_then(|heights| {
                Some(SurfaceHeights {
                    texture: images
                        .iter()
                        .find(|image| image.file == heights.file)?
                        .texture,
                    channel: TextureChannel::R,
                    scale: heights.scale,
                    bias: 0.0,
                    tiling: heights.tiling,
                    offset: heights.offset,
                })
            });
        }
        Err(reason) => super::drawn_materials::note_unreadable(
            unreadable_textures,
            &document,
            format!("the MaterialX document does not read: {reason}"),
        ),
    }
    Ok(Some(DrawnMaterialX {
        document,
        material: material_name,
        images,
        reflected_roughness,
        heights,
        given,
    }))
}

/// `path` with each `..` taken with the folder before it, as USD resolves an asset's path, so an
/// image a document reaches from a folder of its own is the one the stage's other materials read.
fn without_steps_back(path: &Path) -> String {
    let mut taken = PathBuf::new();
    for part in path.components() {
        let steps_out_of_a_folder = part == Component::ParentDir
            && matches!(taken.components().next_back(), Some(Component::Normal(_)));
        if steps_out_of_a_folder {
            taken.pop();
        } else {
            taken.push(part);
        }
    }
    taken.to_string_lossy().into_owned()
}

/// The channel `read` reads of the image it names, as the shaders read it: the texture where the
/// surface's own coordinates reach it, and otherwise, as where a document tiles it, its mean, as
/// a texture read holds no coordinates of its own. `None` for an image that did not decode.
fn roughness_read(
    read: &DocumentImageRead,
    images: &[MaterialXImage],
    textures: &[DrawnTexture],
) -> Option<MaterialInput<f32>> {
    let texture = images.iter().find(|image| image.file == read.file)?.texture;
    if read.at_the_surfaces_own_coordinates {
        return Some(MaterialInput::Texture(TextureRead {
            texture,
            channel: read.channel,
            scale: [1.0; 4],
            bias: [0.0; 4],
            srgb: read.srgb && !textures.get(texture)?.texels.is_float(),
            wrap: read.wrap,
            coordinates: TextureCoordinatesRead::default(),
        }));
    }
    textures
        .get(texture)
        .and_then(|texture| texture.texels.mean_of(read.channel, read.srgb))
        .map(MaterialInput::Value)
}

#[cfg(test)]
mod tests;
