// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The layers a Scene node's stage writes into its scratch folder beside the scene file: the
//! wired layer, the session layer whose opinions are what wires drive; the driven layer, which
//! holds the parts of the scene nodes down the scene wire drive, such as a Model node whose Part
//! names one; the added layer, which holds each object such a node added; the lights layer, which
//! holds each light a Light node added; the cameras layer, which holds each camera a Scene Camera
//! node added; and the empty root a scene that starts at such a node opens
//! on. A layer replaced while the stage is open is replaced in memory, its file left as it was.
//!
//! The session layer stack is, strongest first, the wired layer, the driven layer, the override
//! layer, the added layer and the lights layer. A wire is stronger than an edit, as a driven part is, and an edit
//! made to an added object is stronger than where its node placed it. Each object is a prim under
//! [`ADDED_PRIM_NAME`] named for its node, referencing its file's default prim, whose type it
//! takes, placed by [`PLACEMENT_OPERATION`] over the transform its file gives that prim, and hidden where its node says it is not visible.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use openusd::{sdf, usd};

mod added_cameras;
mod added_lights;
mod added_materials;
mod driven_parts;
mod layers_in_memory;

pub(crate) use added_cameras::usda_of_the_added_cameras;
pub use added_cameras::{ADDED_CAMERAS_PRIM_NAME, AddedCamera};
pub(crate) use added_lights::usda_of_the_added_lights;
pub use added_lights::{ADDED_LIGHTS_PRIM_NAME, AddedLight};
pub(crate) use added_materials::usda_of_the_added_materials;
pub use added_materials::{ADDED_MATERIALS_PRIM_NAME, AddedMaterial};
pub use driven_parts::DrivenPart;
pub(crate) use driven_parts::usda_of_the_driven_parts;
pub(crate) use layers_in_memory::{LayersInMemory, ReadsLayersInMemory};

use crate::gltf_scene_layer::{unique_prim_name, usda_of_the_gltf_scene};
use crate::scene_drawing::{RESET_XFORM_STACK, XFORM_OP_ORDER, order_of};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage::SceneFileKind;

/// The name of the prim every added object is placed under, at the stage's root.
pub const ADDED_PRIM_NAME: &str = "Added";

/// The operation that places an added object, outside every operation its file gives its own
/// default prim: named apart from USD's plain `xformOp:transform`, which that prim may have.
pub const PLACEMENT_OPERATION: &str = "xformOp:transform:placement";
/// The transform operation that alone places a part of the scene a node drives, or a light or a
/// camera one adds.
pub(crate) const TRANSFORM_OPERATION: &str = "xformOp:transform";

/// What an object's file is added from: the layer referenced, a USD file itself or the USD layer
/// a glTF or GLB file was read into, and the operations its default prim lists as its transform.
#[derive(Debug, Clone)]
pub(crate) struct ReferencedFile {
    pub(crate) layer: PathBuf,
    pub(crate) own_operations: Vec<String>,
}

/// The wired layer's file in the stage's scratch folder: the session layer, over the others.
pub(crate) const WIRED_LAYER_FILE_NAME: &str = "wired.usda";

/// The driven layer's file in the stage's scratch folder.
pub(crate) const DRIVEN_LAYER_FILE_NAME: &str = "driven.usda";

/// What the wired layer holds as it opens: the driven, override, added, lights, materials
/// and cameras layers beneath it, strongest first, and no opinions.
pub(crate) fn a_wired_layer_over_the_override_layer() -> String {
    let sublayers = [
        DRIVEN_LAYER_FILE_NAME,
        OVERRIDE_LAYER_FILE_NAME,
        ADDED_LAYER_FILE_NAME,
        ADDED_LIGHTS_LAYER_FILE_NAME,
        ADDED_MATERIALS_LAYER_FILE_NAME,
        ADDED_CAMERAS_LAYER_FILE_NAME,
    ]
    .map(|file_name| format!("        @./{file_name}@"))
    .join(",\n");
    format!("#usda 1.0\n(\n    subLayers = [\n{sublayers}\n    ]\n)\n")
}

/// Where a replacing override layer is written and checked before it takes the override
/// layer's place.
pub(crate) const REPLACING_OVERRIDE_LAYER_FILE_NAME: &str = "overrides-replacing.usda";

/// What an empty override layer holds: a USDA header and no opinions.
pub(crate) const AN_EMPTY_OVERRIDE_LAYER: &str = "#usda 1.0\n";

/// The override layer's file in the stage's scratch folder, written from the text the node
/// holds before the stage opens it.
pub(crate) const OVERRIDE_LAYER_FILE_NAME: &str = "overrides.usda";

/// A glTF or GLB file, read into this USD layer in its scratch folder.
pub(crate) const GLTF_SCENE_LAYER_FILE_NAME: &str = "gltf-scene.usda";

/// The added layer's file in the stage's scratch folder.
pub(crate) const ADDED_LAYER_FILE_NAME: &str = "added.usda";

/// The lights layer's file in the stage's scratch folder.
pub(crate) const ADDED_LIGHTS_LAYER_FILE_NAME: &str = "added-lights.usda";

/// The cameras layer's file in the stage's scratch folder.
pub(crate) const ADDED_CAMERAS_LAYER_FILE_NAME: &str = "added-cameras.usda";

/// The materials layer's file in the stage's scratch folder.
pub(crate) const ADDED_MATERIALS_LAYER_FILE_NAME: &str = "added-materials.usda";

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
    /// Whether it is drawn as many copies, as an Instances node's shape is, rather than once
    /// where it is placed.
    pub instanced: bool,
    /// The path of the material it is drawn with in place of its file's own.
    pub material: Option<String>,
}

/// An added object's prim, by its path, with what of it settles its meshes: its file, whether it is
/// drawn, and the material it is drawn with in place of its file's own.
pub(crate) type AddedPrim = (String, PathBuf, Option<bool>, Option<String>);

/// The added layer's text, each object's prim in it, and the path of each drawn as many copies.
#[derive(Debug)]
pub(crate) struct AddedLayer {
    pub(crate) usda: String,
    pub(crate) prims: Vec<AddedPrim>,
    pub(crate) instanced: Vec<String>,
}

/// The added layer holding `objects`, each file among them read the first time it is added and
/// the layer it is referenced from taken from `converted` after, by its file: a USD file itself,
/// once its default prim is found, and a glTF or GLB file read into a USD layer in its own
/// folder under `scratch_folder`. A USD file that names no default prim is refused, as a
/// reference to it composes nothing.
pub(crate) fn usda_of_the_added_objects(
    objects: &[AddedObject],
    scratch_folder: &Path,
    converted: &mut HashMap<PathBuf, ReferencedFile>,
) -> Result<AddedLayer, SceneRefusal> {
    let mut prims = Vec::with_capacity(objects.len());
    let mut instanced = Vec::new();
    if objects.is_empty() {
        return Ok(AddedLayer {
            usda: AN_EMPTY_ADDED_LAYER.to_owned(),
            prims,
            instanced,
        });
    }
    let mut usda = format!("#usda 1.0\n\ndef Xform \"{ADDED_PRIM_NAME}\"\n{{\n");
    let mut names = HashSet::new();
    for (index, object) in objects.iter().enumerate() {
        let name = unique_prim_name(Some(&object.name), "Object", index, &mut names);
        let shape = std::fs::canonicalize(&object.shape).map_err(|_| SceneRefusal::Missing {
            path: object.shape.clone(),
        })?;
        let referenced = match (converted.get(&shape), SceneFileKind::of_the_file(&shape)?) {
            (Some(referenced), _) => referenced.clone(),
            (None, SceneFileKind::Usd) => {
                let Some(default_prim) = default_prim_of(&shape)? else {
                    return Err(SceneRefusal::unreadable(
                        &shape,
                        "it names no default prim, so nothing of it can be added".to_owned(),
                    ));
                };
                let referenced = ReferencedFile {
                    own_operations: operations_of_the_prim_in(&shape, &default_prim)?,
                    layer: shape.clone(),
                };
                converted.insert(shape, referenced.clone());
                referenced
            }
            (None, SceneFileKind::Gltf) => gltf_scene_layer_of(shape, scratch_folder, converted)?,
        };
        if !is_finite(&object.placement) {
            return Err(SceneRefusal::unreadable(
                &object.shape,
                NOT_FINITE.to_owned(),
            ));
        }
        let _ = write!(
            usda,
            "    def \"{name}\" (\n        prepend references = @{}@\n    )\n    {{\n",
            usda_asset_path(&referenced.layer)?
        );
        write_placement_opinion(
            &mut usda,
            "        ",
            &object.placement,
            &referenced.own_operations,
        );
        if !object.visible {
            usda.push_str("        token visibility = \"invisible\"\n");
        }
        if let Some(material) = &object.material {
            write_material_opinions(&mut usda, "        ", material);
        }
        usda.push_str("    }\n");
        let path = format!("/{ADDED_PRIM_NAME}/{name}");
        if object.instanced {
            instanced.push(path.clone());
        }
        prims.push((
            path,
            object.shape.clone(),
            Some(object.visible),
            object.material.clone(),
        ));
    }
    usda.push_str("}\n");
    Ok(AddedLayer {
        usda,
        prims,
        instanced,
    })
}

/// The USD layer the glTF or GLB file at `file` is read into, in a folder of its own under
/// `scratch_folder` the first time, and taken from `converted` after.
fn gltf_scene_layer_of(
    file: PathBuf,
    scratch_folder: &Path,
    converted: &mut HashMap<PathBuf, ReferencedFile>,
) -> Result<ReferencedFile, SceneRefusal> {
    if let Some(referenced) = converted.get(&file) {
        return Ok(referenced.clone());
    }
    let folder = scratch_folder
        .join("added")
        .join(converted.len().to_string());
    std::fs::create_dir_all(&folder)
        .map_err(|failure| SceneRefusal::scratch_folder(&folder, failure))?;
    let layer = usda_of_the_gltf_scene(&file, &folder)?;
    let written = written_into(&folder, GLTF_SCENE_LAYER_FILE_NAME, &layer)?;
    let referenced = ReferencedFile {
        layer: written,
        // The scene's root, which holds the file's nodes and has no transform.
        own_operations: Vec::new(),
    };
    converted.insert(file, referenced.clone());
    Ok(referenced)
}

/// Write the opinions that draw a prim, and every prim under it, with the material at `material`
/// in place of their own, for every purpose a renderer reads a binding for.
pub(crate) fn write_material_opinions(text: &mut String, indent: &str, material: &str) {
    for binding in ["material:binding", "material:binding:preview"] {
        let _ = writeln!(
            text,
            "{indent}rel {binding} = <{material}> (\n{indent}    bindMaterialAs = \"strongerThanDescendants\"\n{indent})"
        );
    }
}

/// The default prim the USD file at `path` names, or `None` where it names none.
pub(crate) fn default_prim_of(path: &Path) -> Result<Option<String>, SceneRefusal> {
    let layer = sdf::Layer::open(layer_path(path)?)
        .map_err(|failure| SceneRefusal::unreadable(path, failure))?;
    Ok(layer.default_prim().map(|token| token.as_str().to_owned()))
}

/// The operations the prim named `prim_name` at the root of the USD file at `path` lists as its
/// transform, composed through whatever that file references, with nothing else of it read.
fn operations_of_the_prim_in(path: &Path, prim_name: &str) -> Result<Vec<String>, SceneRefusal> {
    let unreadable = |failure: &dyn std::fmt::Display| SceneRefusal::unreadable(path, failure);
    let prim_path = sdf::Path::new(&format!("/{}", prim_name.trim_start_matches('/')))
        .map_err(|failure| unreadable(&failure))?;
    let alone = usd::StagePopulationMask::new([prim_path.clone()])
        .map_err(|failure| unreadable(&failure))?;
    let stage = usd::Stage::builder()
        .mask(alone)
        .open(layer_path(path)?)
        .map_err(|failure| unreadable(&failure))?;
    let prim = stage.prim(prim_path).map_err(SceneRefusal::stage)?;
    Ok(order_of(&prim)?
        .iter()
        .map(|operation| operation.as_str().to_owned())
        .collect())
}

/// `numbers`, a matrix multiplying a column row by row, as USD's matrix multiplying a row: the
/// same numbers, transposed. Its own inverse.
pub(crate) fn transposed(numbers: [f64; 16]) -> [f64; 16] {
    std::array::from_fn(|index| numbers[(index % 4) * 4 + index / 4])
}

/// A `Transform`'s 16 numbers as the rows of a USD `matrix4d`.
pub(crate) fn rows_of(numbers: [f64; 16]) -> [[f64; 4]; 4] {
    let numbers = transposed(numbers);
    std::array::from_fn(|row| std::array::from_fn(|column| numbers[row * 4 + column]))
}

/// Why a placement holding a number that is not finite is refused.
pub(crate) const NOT_FINITE: &str = "its placement holds a number that is not finite";

/// Whether every number of `rows` is finite, as a placement USDA can hold.
pub(crate) fn is_finite(rows: &[[f64; 4]; 4]) -> bool {
    rows.iter().flatten().all(|number| number.is_finite())
}

/// Write the opinions that place a prim by `rows` alone, each line indented by `indent`.
pub(crate) fn write_transform_opinion(text: &mut String, indent: &str, rows: &[[f64; 4]; 4]) {
    let _ = write!(text, "{indent}matrix4d {TRANSFORM_OPERATION} = ");
    write_matrix4d(text, rows);
    let _ = writeln!(
        text,
        "\n{indent}uniform token[] {XFORM_OP_ORDER} = [\"{TRANSFORM_OPERATION}\"]"
    );
}

/// Write the opinions that place a prim by `rows` over `own_operations`, those its file lists as
/// its own transform. One that drops the transforms above it is still placed by its node.
fn write_placement_opinion(
    text: &mut String,
    indent: &str,
    rows: &[[f64; 4]; 4],
    own_operations: &[String],
) {
    let _ = write!(text, "{indent}matrix4d {PLACEMENT_OPERATION} = ");
    write_matrix4d(text, rows);
    let _ = write!(
        text,
        "\n{indent}uniform token[] {XFORM_OP_ORDER} = [\"{PLACEMENT_OPERATION}\""
    );
    let own = own_operations
        .iter()
        .rposition(|operation| operation == RESET_XFORM_STACK)
        .map_or(own_operations, |reset| &own_operations[reset + 1..]);
    for operation in own {
        let _ = write!(text, ", \"{operation}\"");
    }
    text.push_str("]\n");
}

/// The prim at `prim_path` on `stage`, refused where the stage defines none.
pub(crate) fn defined_prim(stage: &usd::Stage, prim_path: &str) -> Result<usd::Prim, SceneRefusal> {
    let no_such_prim = || SceneRefusal::NoSuchPrim {
        path: prim_path.to_owned(),
    };
    let path = sdf::Path::new(prim_path).map_err(|_| no_such_prim())?;
    let prim = stage.prim(path).map_err(SceneRefusal::stage)?;
    prim.is_defined()
        .map_err(SceneRefusal::stage)?
        .then_some(prim)
        .ok_or_else(no_such_prim)
}

/// Whether the prim at `path` is one that the layers of what nodes add define, or under one.
pub(crate) fn is_under_what_nodes_add(path: &str) -> bool {
    [
        ADDED_PRIM_NAME,
        ADDED_LIGHTS_PRIM_NAME,
        ADDED_CAMERAS_PRIM_NAME,
        ADDED_MATERIALS_PRIM_NAME,
    ]
    .iter()
    .any(|name| is_under_the_prim_of(path, name))
}

/// Whether the prim at `path` is the one named `name` at the stage's root, or under it.
pub(crate) fn is_under_the_prim_of(path: &str, name: &str) -> bool {
    path.trim_start_matches('/').split('/').next() == Some(name)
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
