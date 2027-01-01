// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The MaterialX document a material of the stage draws through, and the values the stage gives
//! that document's inputs over its own.

use openusd::{gf, sdf, vt};

use super::SceneStage;
use crate::scene_drawing::{
    GivenMaterialXValue, MaterialXSource, attribute_giving, bound_material_path, given_values,
    materialx_source_of,
};
use crate::scene_refusal::SceneRefusal;

impl SceneStage {
    /// The MaterialX document the material prim at `material_path` draws through, or `None` for a
    /// prim that names none.
    pub fn materialx_source_of(
        &self,
        material_path: &str,
    ) -> Result<Option<MaterialXSource>, SceneRefusal> {
        materialx_source_of(self.stage()?, &self.defined_prim(material_path)?)
    }

    /// The path of the material the prim at `prim_path` is drawn with, or `None` for a prim bound
    /// to none the stage holds.
    pub fn bound_material_of(&self, prim_path: &str) -> Result<Option<String>, SceneRefusal> {
        let prim = self.defined_prim(prim_path)?;
        let Some(bound) = bound_material_path(self.stage()?, prim.path())? else {
            return Ok(None);
        };
        // A binding may name a prim the scene lacks.
        let Ok(path) = sdf::Path::new(&bound) else {
            return Ok(None);
        };
        let material = self.stage()?.prim(path).map_err(SceneRefusal::stage)?;
        let is_held = material.is_defined().map_err(SceneRefusal::stage)?;
        Ok(is_held.then_some(bound))
    }

    /// Each value the material prim at `material_path` gives an input of its document.
    pub fn given_materialx_values_of(
        &self,
        material_path: &str,
    ) -> Result<Vec<GivenMaterialXValue>, SceneRefusal> {
        given_values(&self.defined_prim(material_path)?)
    }

    /// Give `input` of the document the material prim at `material_path` draws through the value
    /// `numbers`, one to four of them, in the override layer. Refuses a prim that draws through no
    /// document, and a number of numbers no input takes.
    pub fn give_a_materialx_value(
        &self,
        material_path: &str,
        input: &str,
        numbers: &[f64],
    ) -> Result<(), SceneRefusal> {
        let material = self.defined_prim(material_path)?;
        if materialx_source_of(self.stage()?, &material)?.is_none() {
            return Err(SceneRefusal::NoMaterialXDocument {
                path: material_path.to_owned(),
                input: input.to_owned(),
            });
        }
        let floats: Vec<f32> = numbers.iter().map(|number| *number as f32).collect();
        let (type_name, value) = match *floats.as_slice() {
            [number] => ("float", vt::Value::from(number)),
            [x, y] => ("float2", vt::Value::from(gf::Vec2f::from([x, y]))),
            [x, y, z] => ("float3", vt::Value::from(gf::Vec3f::from([x, y, z]))),
            [x, y, z, w] => ("float4", vt::Value::from(gf::Vec4f::from([x, y, z, w]))),
            _ => {
                return Err(SceneRefusal::MisshapenMaterialValue {
                    input: input.to_owned(),
                    expected: "one to four numbers",
                });
            }
        };
        self.edit_overrides()?;
        material
            .create_attribute(attribute_giving(input), type_name)
            .map_err(SceneRefusal::authoring)?
            .set(value)
            .map_err(SceneRefusal::authoring)?;
        Ok(())
    }
}
