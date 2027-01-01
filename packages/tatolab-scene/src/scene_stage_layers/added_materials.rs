// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The materials layer: a `Material` prim for each material a Material node hands down the scene
//! wire, drawing through a MaterialX document or referencing one of a scene file's own, with the
//! values the node gives its inputs over it, so many objects are bound to the one prim.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use openusd::sdf;
use pyo3::FromPyObject;

use super::{AN_EMPTY_ADDED_LAYER, ReferencedFile, gltf_scene_layer_of, usda_asset_path};
use crate::gltf_scene_layer::unique_prim_name;
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage::SceneFileKind;

/// The name of the prim every added material is placed under, at the stage's root.
pub const ADDED_MATERIALS_PRIM_NAME: &str = "AddedMaterials";

/// The shader prim naming a material's MaterialX document, under the material.
const MATERIALX_SHADER_NAME: &str = "mtlx";

/// A value given one attribute of a material: the prim under the material that holds it, empty
/// for the material itself, the attribute, and one to four numbers.
type GivenValue = (String, String, Vec<f64>);

/// One material a Material node hands down the scene wire, as Python's `MaterialState` holds it.
#[derive(Debug, Clone, PartialEq, FromPyObject)]
pub struct AddedMaterial {
    /// The node's name for it, which names its prim under [`ADDED_MATERIALS_PRIM_NAME`].
    pub name: String,
    /// The `.mtlx` document it draws through, or the scene file it is one of.
    pub document: PathBuf,
    /// The material's name in the document, empty for its first; or its prim's path in the scene
    /// file, which begins with `/`.
    pub material: String,
    /// The values given its inputs.
    pub values: Vec<GivenValue>,
}

impl AddedMaterial {
    fn refused(&self, reason: &str) -> SceneRefusal {
        SceneRefusal::unreadable(
            &PathBuf::from(format!("the material {}", self.name)),
            reason.to_owned(),
        )
    }

    /// The opinions the prim named `name` holds beside the values given: a reference to the
    /// scene file's material, or a shader naming the document.
    fn write_what_it_draws_through(
        &self,
        usda: &mut String,
        name: &str,
        scratch_folder: &Path,
        converted: &mut HashMap<PathBuf, ReferencedFile>,
    ) -> Result<(), SceneRefusal> {
        let file = std::fs::canonicalize(&self.document).map_err(|_| SceneRefusal::Missing {
            path: self.document.clone(),
        })?;
        if self.material.starts_with('/') {
            if !sdf::Path::new(&self.material).is_ok_and(|path| path.is_prim()) {
                return Err(self.refused("the prim it is taken from is not a prim's path"));
            }
            let layer = match SceneFileKind::of_the_file(&file)? {
                SceneFileKind::Usd => file,
                SceneFileKind::Gltf => gltf_scene_layer_of(file, scratch_folder, converted)?.layer,
            };
            let _ = writeln!(
                usda,
                "    def Material \"{name}\" (\n        prepend references = @{}@<{}>\n    )\n    {{",
                usda_asset_path(&layer)?,
                self.material
            );
            return Ok(());
        }
        if self.material.contains(['"', '\\', '\n', '\r']) {
            return Err(
                self.refused("the name of its material holds a character no document's does")
            );
        }
        let shader = format!("/{ADDED_MATERIALS_PRIM_NAME}/{name}/{MATERIALX_SHADER_NAME}");
        let _ = writeln!(
            usda,
            "    def Material \"{name}\"\n    {{\n        token outputs:mtlx:surface.connect = <{shader}.outputs:out>\n\n        def Shader \"{MATERIALX_SHADER_NAME}\"\n        {{\n            uniform token info:implementationSource = \"sourceAsset\"\n            uniform asset info:mtlx:sourceAsset = @{}@\n            uniform token info:mtlx:sourceAsset:subIdentifier = \"{}\"\n            token outputs:out\n        }}",
            usda_asset_path(&file)?,
            self.material
        );
        Ok(())
    }

    /// Each value given, an opinion of the material's own prim or of one under it.
    fn write_the_values(&self, usda: &mut String) -> Result<(), SceneRefusal> {
        for (prim, attribute, numbers) in &self.values {
            let named_well = attribute.split(':').all(sdf::Path::is_valid_identifier)
                && (prim.is_empty() || prim.split('/').all(sdf::Path::is_valid_identifier));
            if !named_well {
                return Err(self.refused(&format!("it has no input {prim} {attribute}")));
            }
            if !numbers.iter().all(|number| number.is_finite()) {
                return Err(self.refused(&format!("its {attribute} is not a finite number")));
            }
            let type_name = match numbers.len() {
                1 => "float",
                2 => "float2",
                3 => "float3",
                4 => "float4",
                _ => {
                    return Err(self.refused(&format!("its {attribute} takes one to four numbers")));
                }
            };
            let written: Vec<String> = numbers.iter().map(ToString::to_string).collect();
            let value = match written.as_slice() {
                [number] => number.clone(),
                several => format!("({})", several.join(", ")),
            };
            let under: Vec<&str> = prim.split('/').filter(|name| !name.is_empty()).collect();
            for name in &under {
                let _ = writeln!(usda, "        over \"{name}\"\n        {{");
            }
            let _ = writeln!(usda, "        {type_name} {attribute} = {value}");
            for _ in &under {
                usda.push_str("        }\n");
            }
        }
        Ok(())
    }
}

/// The materials layer holding `materials`, each a prim under [`ADDED_MATERIALS_PRIM_NAME`] named
/// for its node, and the path of each one's prim in it. A glTF file one is taken from is read into
/// a USD layer once, kept in `converted` by its file.
pub(crate) fn usda_of_the_added_materials(
    materials: &[AddedMaterial],
    scratch_folder: &Path,
    converted: &mut HashMap<PathBuf, ReferencedFile>,
) -> Result<(String, Vec<String>), SceneRefusal> {
    if materials.is_empty() {
        return Ok((AN_EMPTY_ADDED_LAYER.to_owned(), Vec::new()));
    }
    let mut paths = Vec::with_capacity(materials.len());
    let mut usda =
        format!("{AN_EMPTY_ADDED_LAYER}\ndef Scope \"{ADDED_MATERIALS_PRIM_NAME}\"\n{{\n");
    let mut names = HashSet::new();
    for (index, material) in materials.iter().enumerate() {
        let name = unique_prim_name(Some(&material.name), "Material", index, &mut names);
        material.write_what_it_draws_through(&mut usda, &name, scratch_folder, converted)?;
        material.write_the_values(&mut usda)?;
        usda.push_str("    }\n");
        paths.push(format!("/{ADDED_MATERIALS_PRIM_NAME}/{name}"));
    }
    usda.push_str("}\n");
    Ok((usda, paths))
}
