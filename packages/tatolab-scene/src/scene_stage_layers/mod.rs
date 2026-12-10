// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The layers a Scene node's stage writes into its scratch folder beside the scene file: the
//! added layer, which holds each object a node down the scene wire added, such as a Model
//! node's, and the empty root a scene that starts at such a node opens on.
//!
//! The added layer sits under the override layer in the session layer stack, so an edit made to
//! an added object is stronger than where its node placed it. Each object is a prim under
//! [`ADDED_PRIM`] named for its node, referencing its file's default prim, placed by one
//! `xformOp:transform`, and hidden where its node says it is not visible.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::gltf_scene_layer::usda_of_the_gltf_scene;
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage::SceneFileKind;

/// The prim every added object is placed under.
pub const ADDED_PRIM: &str = "/Added";

/// The added layer's file in the stage's scratch folder.
pub const ADDED_LAYER_FILE_NAME: &str = "added.usda";

/// What the added layer holds before any object is added: a USDA header and no opinions.
pub const AN_EMPTY_ADDED_LAYER: &str = "#usda 1.0\n";

/// The root layer a scene that starts at a node adding an object opens on, Y up.
pub const AN_EMPTY_SCENE: &str = "#usda 1.0\n(\n    upAxis = \"Y\"\n)\n";

/// The empty root layer's file in the stage's scratch folder.
pub const EMPTY_SCENE_FILE_NAME: &str = "empty-scene.usda";

/// One object a node down the scene wire adds to the stage.
#[derive(Debug, Clone, PartialEq)]
pub struct AddedObject {
    /// The node's name for it, which names its prim under [`ADDED_PRIM`].
    pub name: String,
    /// Its file: a USD, USDZ, glTF or GLB file, whose default prim it is.
    pub shape: PathBuf,
    /// Where it is placed, as the rows of a USD `matrix4d`, which multiplies a row.
    pub placement: [[f64; 4]; 4],
    /// Whether it is drawn.
    pub visible: bool,
}

/// The added layer holding `objects`, each glTF or GLB file among them read into a USD layer
/// in its own folder under `scratch_folder` first.
pub fn usda_of_the_added_objects(
    objects: &[AddedObject],
    scratch_folder: &Path,
) -> Result<String, SceneRefusal> {
    if objects.is_empty() {
        return Ok(AN_EMPTY_ADDED_LAYER.to_owned());
    }
    let mut usda = format!("#usda 1.0\n\ndef Xform \"{}\"\n{{\n", &ADDED_PRIM[1..]);
    let mut names = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        let name = unique_prim_name(&object.name, index, &names);
        names.push(name.clone());
        let referenced = match SceneFileKind::of_the_file(&object.shape)? {
            SceneFileKind::Usd => object.shape.clone(),
            SceneFileKind::Gltf => {
                let folder = scratch_folder.join("added").join(&name);
                std::fs::create_dir_all(&folder)
                    .map_err(|failure| SceneRefusal::scratch_folder(&folder, failure))?;
                let layer = usda_of_the_gltf_scene(&object.shape, &folder)?;
                written_into(&folder, "gltf-scene.usda", &layer)?
            }
        };
        let rows = object
            .placement
            .iter()
            .map(|row| format!("({}, {}, {}, {})", row[0], row[1], row[2], row[3]))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = write!(
            usda,
            "    def Xform \"{name}\" (\n        prepend references = @{}@\n    )\n    {{\n        matrix4d xformOp:transform = ({rows})\n        uniform token[] xformOpOrder = [\"xformOp:transform\"]\n",
            layer_path(&referenced)?
        );
        if !object.visible {
            usda.push_str("        token visibility = \"invisible\"\n");
        }
        usda.push_str("    }\n");
    }
    usda.push_str("}\n");
    Ok(usda)
}

/// `name` as a prim name: each character that cannot be in one an underscore, led by one where
/// it starts with a digit, `Object_<index>` where nothing is left, and numbered after any of
/// `taken` it would repeat.
fn unique_prim_name(name: &str, index: usize, taken: &[String]) -> String {
    let mut prim_name: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if prim_name.is_empty() {
        prim_name = format!("Object_{index}");
    } else if prim_name.starts_with(|character: char| character.is_ascii_digit()) {
        prim_name.insert(0, '_');
    }
    let mut unique = prim_name.clone();
    let mut number = 1;
    while taken.contains(&unique) {
        unique = format!("{prim_name}_{number}");
        number += 1;
    }
    unique
}

/// Write `text` into `file_name` in `folder`, handing back its path.
pub fn written_into(folder: &Path, file_name: &str, text: &str) -> Result<PathBuf, SceneRefusal> {
    let path = folder.join(file_name);
    std::fs::write(&path, text).map_err(|failure| SceneRefusal::scratch_folder(folder, failure))?;
    Ok(path)
}

/// `path` as the text a layer names it by.
pub fn layer_path(path: &Path) -> Result<&str, SceneRefusal> {
    path.to_str().ok_or_else(|| SceneRefusal::PathNotUtf8 {
        path: path.to_path_buf(),
    })
}

/// Refuse the override layer at `path` unless it opens on its own, so a broken override layer
/// is refused as the override layer and not blamed on the scene file. The reason names the
/// layer by its file name: the scratch folder differs on each opening, and a reason that
/// changed each time would be reported as new each time.
pub fn refuse_an_unreadable_override_layer(path: &str) -> Result<(), SceneRefusal> {
    openusd::usd::Stage::open(path)
        .map(drop)
        .map_err(|failure| SceneRefusal::OverridesUnreadable {
            reason: failure
                .to_string()
                .replace(path, crate::scene_stage::OVERRIDE_LAYER_FILE_NAME),
        })
}

#[cfg(test)]
mod tests;
