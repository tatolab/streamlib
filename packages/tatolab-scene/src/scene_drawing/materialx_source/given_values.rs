// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The values a stage gives the inputs of a material's MaterialX document, over the document's
//! own: each an attribute of the material prim under `inputs:`, named by the node of the document
//! and its input with `:` between them, such as `inputs:parquet_surface:specular_roughness`. A
//! node in a node graph has its graph's name before its own.

use openusd::{gf, usd};

use crate::scene_drawing::{number_of, triple_of};
use crate::scene_refusal::SceneRefusal;

/// What the attribute giving a document's input its value begins with.
const INPUT_NAMESPACE: &str = "inputs:";

/// A value a stage gives one input of a MaterialX document.
#[derive(Debug, Clone, PartialEq)]
pub struct GivenMaterialXValue {
    /// The input, by the node's name and its own with `:` between them.
    pub input: String,
    /// The value's numbers, a `bool`'s 0 or 1; one alone goes to every component of the input.
    pub numbers: Vec<f64>,
}

/// The attribute of a material prim that gives `input` its value.
pub fn attribute_giving(input: &str) -> String {
    format!("{INPUT_NAMESPACE}{input}")
}

/// Every value `material` gives an input of its MaterialX document.
pub fn given_values(material: &usd::Prim) -> Result<Vec<GivenMaterialXValue>, SceneRefusal> {
    Ok(material
        .property_names()
        .map_err(SceneRefusal::stage)?
        .iter()
        .filter_map(|name| {
            // An input of the material itself has no node before it.
            let input = name.as_str().strip_prefix(INPUT_NAMESPACE)?;
            input.contains(':').then_some(())?;
            Some(GivenMaterialXValue {
                numbers: numbers_of(&material.attribute(name.as_str()))?,
                input: input.to_owned(),
            })
        })
        .collect())
}

/// The numbers `attribute` holds, of any type an edit or a wire gives an input its value as.
fn numbers_of(attribute: &usd::Attribute) -> Option<Vec<f64>> {
    if let Some(number) = number_of(attribute) {
        return Some(vec![number]);
    }
    if let Some(numbers) = triple_of(attribute) {
        return Some(numbers.to_vec());
    }
    if let Ok(Some(toggle)) = attribute.get::<bool>() {
        return Some(vec![f64::from(u8::from(toggle))]);
    }
    if let Ok(Some(number)) = attribute.get::<i32>() {
        return Some(vec![f64::from(number)]);
    }
    if let Ok(Some(pair)) = attribute.get::<gf::Vec2f>() {
        return Some([pair.x, pair.y].map(f64::from).to_vec());
    }
    let four = attribute.get::<gf::Vec4f>().ok().flatten()?;
    Some([four.x, four.y, four.z, four.w].map(f64::from).to_vec())
}
