// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The layers a Scene node's stage writes into its scratch folder beside the scene file: the
//! added layer, which holds each object a node down the scene wire added, such as a Model
//! node's, and the empty root a scene that starts at such a node opens on.
//!
//! The added layer sits under the override layer in the session layer stack, so an edit made to
//! an added object is stronger than where its node placed it. Each object is a prim under
//! [`ADDED_PRIM_NAME`] named for its node, referencing its file's default prim, whose type it
//! takes, placed by one `xformOp:transform`, and hidden where its node says it is not visible.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use openusd::{sdf, usd};

mod driven_parts;

pub use driven_parts::DrivenPart;

use crate::gltf_scene_layer::{unique_prim_name, usda_of_the_gltf_scene};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage::SceneFileKind;

/// The name of the prim every added object is placed under, at the stage's root.
pub const ADDED_PRIM_NAME: &str = "Added";

/// The override layer's file in the stage's scratch folder, written from the text the node
/// holds before the stage opens it.
pub(crate) const OVERRIDE_LAYER_FILE_NAME: &str = "overrides.usda";

/// A glTF or GLB file, read into this USD layer in its scratch folder.
pub(crate) const GLTF_SCENE_LAYER_FILE_NAME: &str = "gltf-scene.usda";

/// The added layer's file in the stage's scratch folder.
pub(crate) const ADDED_LAYER_FILE_NAME: &str = "added.usda";

/// What the added layer holds before any object is added: a USDA header and no opinions.
pub(crate) const AN_EMPTY_ADDED_LAYER: &str = "#usda 1.0\n";

/// The root layer a scene that starts at a node adding an object opens on, Y up.
pub(crate) const AN_EMPTY_SCENE: &str = "#usda 1.0\n(\n    upAxis = \"Y\"\n)\n";

/// The empty root layer's file in the stage's scratch folder.
pub(crate) const EMPTY_SCENE_FILE_NAME: &str = "empty-scene.usda";

/// One object a node down the scene wire adds to the stage.
#[derive(Debug, Clone, PartialEq)]
pub struct AddedObject {
    /// The node's name for it, which names its prim under [`ADDED_PRIM_NAME`].
    pub name: String,
    /// Its file: a USD, USDZ, glTF or GLB file, whose default prim it is.
    pub shape: PathBuf,
    /// Where it is placed, as the rows of a USD `matrix4d`, which multiplies a row.
    pub placement: [[f64; 4]; 4],
    /// Whether it is drawn.
    pub visible: bool,
}

/// The added layer's text, and the path of each object's prim in it with its file.
#[derive(Debug)]
pub(crate) struct AddedLayer {
    pub(crate) usda: String,
    pub(crate) prims: Vec<(String, PathBuf)>,
}

/// The added layer holding `objects` and driving `parts` of `stage`, each glTF or GLB file
/// among the objects read into a USD layer in its own folder under `scratch_folder` the first
/// time it is added, and taken from `converted` after, by its file.
pub(crate) fn usda_of_the_added_objects(
    objects: &[AddedObject],
    parts: &[DrivenPart],
    stage: &usd::Stage,
    scratch_folder: &Path,
    converted: &mut HashMap<PathBuf, PathBuf>,
) -> Result<AddedLayer, SceneRefusal> {
    let mut prims = Vec::with_capacity(objects.len());
    let driven = driven_parts::usda_of_the_driven_parts(parts, stage)?;
    if objects.is_empty() {
        return Ok(AddedLayer {
            usda: format!("{AN_EMPTY_ADDED_LAYER}\n{driven}"),
            prims,
        });
    }
    let mut usda = format!("#usda 1.0\n\ndef Xform \"{ADDED_PRIM_NAME}\"\n{{\n");
    let mut names = HashSet::new();
    for (index, object) in objects.iter().enumerate() {
        let name = unique_prim_name(Some(&object.name), "Object", index, &mut names);
        let shape = std::fs::canonicalize(&object.shape).map_err(|_| SceneRefusal::Missing {
            path: object.shape.clone(),
        })?;
        let referenced = match SceneFileKind::of_the_file(&shape)? {
            SceneFileKind::Usd => shape,
            SceneFileKind::Gltf => match converted.get(&shape) {
                Some(layer) => layer.clone(),
                None => {
                    let folder = scratch_folder
                        .join("added")
                        .join(converted.len().to_string());
                    std::fs::create_dir_all(&folder)
                        .map_err(|failure| SceneRefusal::scratch_folder(&folder, failure))?;
                    let layer = usda_of_the_gltf_scene(&shape, &folder)?;
                    let written = written_into(&folder, GLTF_SCENE_LAYER_FILE_NAME, &layer)?;
                    converted.insert(shape, written.clone());
                    written
                }
            },
        };
        if object
            .placement
            .iter()
            .flatten()
            .any(|number| !number.is_finite())
        {
            return Err(SceneRefusal::unreadable(
                &object.shape,
                "its placement holds a number that is not finite".to_owned(),
            ));
        }
        let _ = write!(
            usda,
            "    def \"{name}\" (\n        prepend references = @{}@\n    )\n    {{\n        matrix4d xformOp:transform = ",
            usda_asset_path(&referenced)?
        );
        write_matrix4d(&mut usda, &object.placement);
        usda.push_str("\n        uniform token[] xformOpOrder = [\"xformOp:transform\"]\n");
        if !object.visible {
            usda.push_str("        token visibility = \"invisible\"\n");
        }
        usda.push_str("    }\n");
        prims.push((format!("/{ADDED_PRIM_NAME}/{name}"), object.shape.clone()));
    }
    usda.push_str("}\n\n");
    usda.push_str(&driven);
    Ok(AddedLayer { usda, prims })
}

/// Refuse the first of `prims`, each added object's prim on `stage` with its file, that took
/// nothing from its file: a file that names no default prim, which a reference composes as
/// nothing.
pub(crate) fn refuse_a_shape_with_no_default_prim(
    stage: &usd::Stage,
    prims: &[(String, PathBuf)],
) -> Result<(), SceneRefusal> {
    for (path, shape) in prims {
        let path = sdf::Path::new(path).map_err(SceneRefusal::stage)?;
        let prim = stage.prim(path).map_err(SceneRefusal::stage)?;
        let typed = prim.type_name().map_err(SceneRefusal::stage)?.is_some();
        if !typed && prim.children().map_err(SceneRefusal::stage)?.is_empty() {
            return Err(SceneRefusal::unreadable(
                shape,
                "it names no default prim, so nothing of it can be added".to_owned(),
            ));
        }
    }
    Ok(())
}

/// `numbers`, a matrix multiplying a column row by row, as USD's matrix multiplying a row: the
/// same numbers, transposed. Its own inverse.
pub(crate) fn transposed(numbers: [f64; 16]) -> [f64; 16] {
    std::array::from_fn(|index| numbers[(index % 4) * 4 + index / 4])
}

/// Write `rows`, a USD `matrix4d`'s rows, as USDA text into `text`.
pub(crate) fn write_matrix4d(text: &mut String, rows: &[[f64; 4]; 4]) {
    text.push_str("( ");
    for (index, [a, b, c, d]) in rows.iter().enumerate() {
        if index > 0 {
            text.push_str(", ");
        }
        let _ = write!(text, "({a}, {b}, {c}, {d})");
    }
    text.push_str(" )");
}

/// `path` as a layer names an asset by between `@`s, refused where USD cannot name it.
fn usda_asset_path(path: &Path) -> Result<&str, SceneRefusal> {
    let text = layer_path(path)?;
    if text.contains(['@', '\n', '\r']) {
        return Err(SceneRefusal::unreadable(
            path,
            "its path holds an `@` or a line break, which a USD layer cannot name".to_owned(),
        ));
    }
    Ok(text)
}

/// Write `text` into `file_name` in `folder`, handing back its path.
pub(crate) fn written_into(
    folder: &Path,
    file_name: &str,
    text: &str,
) -> Result<PathBuf, SceneRefusal> {
    let path = folder.join(file_name);
    std::fs::write(&path, text).map_err(|failure| SceneRefusal::scratch_folder(folder, failure))?;
    Ok(path)
}

/// `path` as the text a layer names it by.
pub(crate) fn layer_path(path: &Path) -> Result<&str, SceneRefusal> {
    path.to_str().ok_or_else(|| SceneRefusal::PathNotUtf8 {
        path: path.to_path_buf(),
    })
}

/// Refuse the override layer at `path` unless it opens on its own, so a broken override layer
/// is refused as the override layer and not blamed on the scene file. The reason names the
/// layer by its file name: the scratch folder differs on each opening, and a reason that
/// changed each time would be reported as new each time.
pub(crate) fn refuse_an_unreadable_override_layer(path: &str) -> Result<(), SceneRefusal> {
    openusd::usd::Stage::open(path)
        .map(drop)
        .map_err(|failure| SceneRefusal::OverridesUnreadable {
            reason: failure.to_string().replace(path, OVERRIDE_LAYER_FILE_NAME),
        })
}

#[cfg(test)]
mod tests;
