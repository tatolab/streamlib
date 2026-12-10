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
use std::path::Path;

use openusd::{sdf, tf, usd};
use quick_xml::events::Event;

use super::{DecodedTextures, DrawnTexture, UnreadableTexture};
use crate::scene_refusal::SceneRefusal;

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
/// the material keeps the colour pass's shading, as does a document that does not read.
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
    let document = super::drawn_materials::resolved_asset_path(&source);
    let material_name = shader
        .attribute("info:mtlx:sourceAsset:subIdentifier")
        .get::<tf::Token>()
        .ok()
        .flatten()
        .filter(|name| !name.as_str().is_empty())
        .map(|name| name.as_str().to_owned());
    let mut images = Vec::new();
    let document_path = Path::new(&document);
    match image_files_of(document_path) {
        Ok(files) => {
            let folder = document_path.parent().unwrap_or(Path::new(""));
            for file in files {
                let resolved = folder.join(&file).to_string_lossy().into_owned();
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
    }))
}

/// Every file a `filename` input of the MaterialX document at `path` names, each after the
/// `fileprefix` in force where it is, in the order the document names them, each once.
fn image_files_of(path: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|failure| failure.to_string())?;
    let mut reader = quick_xml::Reader::from_str(&text);
    // The `fileprefix` each open element puts in force, the document's outermost.
    let mut prefixes: Vec<String> = vec![String::new()];
    let mut files = Vec::new();
    loop {
        let event = reader.read_event().map_err(|failure| failure.to_string())?;
        let (element, opens) = match &event {
            Event::Start(element) => (element, true),
            Event::Empty(element) => (element, false),
            Event::End(_) => {
                if prefixes.len() > 1 {
                    prefixes.pop();
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let attribute = |name: &str| -> Option<String> {
            element
                .try_get_attribute(name)
                .ok()
                .flatten()
                .and_then(|value| value.unescape_value().ok().map(|value| value.into_owned()))
        };
        let prefix =
            attribute("fileprefix").unwrap_or_else(|| prefixes.last().cloned().unwrap_or_default());
        if element.name().as_ref() == b"input"
            && attribute("type").as_deref() == Some("filename")
            && let Some(value) = attribute("value").filter(|value| !value.is_empty())
        {
            let file = format!("{prefix}{value}");
            if !files.contains(&file) {
                files.push(file);
            }
        }
        if opens {
            prefixes.push(prefix);
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests;
