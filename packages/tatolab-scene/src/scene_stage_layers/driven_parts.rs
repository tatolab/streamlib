// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The driven layer: the parts of the opened scene that nodes down the scene wire drive, such as
//! a Model node whose Part names an object already there, each an `over` that places it, or for
//! a face anchor sets its head transform, and shows or hides it. It is stronger than the
//! override layer, so a wire beats an edit, as a typed path's wire does.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use openusd::{sdf, usd};

use super::{
    ADDED_PRIM_NAME, AN_EMPTY_ADDED_LAYER, NOT_FINITE, defined_prim, is_finite,
    write_material_opinions, write_matrix4d, write_transform_opinion,
};
use crate::scene_drawing::{HEAD_TRANSFORM, is_face_anchor};
use crate::scene_refusal::SceneRefusal;

/// A part of the opened scene a node down the scene wire drives.
#[derive(Debug, Clone, PartialEq)]
pub struct DrivenPart {
    /// The part's prim, by its path, such as `/World/Lamp`.
    pub path: String,
    /// Where it is placed, as the rows of a USD `matrix4d`, which multiplies a row; for a face
    /// anchor, its head transform. With none, it keeps its own.
    pub placement: Option<[[f64; 4]; 4]>,
    /// Whether it is drawn. With none, it stays hidden or shown as it is.
    pub visible: Option<bool>,
    /// The path of the material it is drawn with in place of its own.
    pub material: Option<String>,
}

impl DrivenPart {
    /// Whether driving it does no more than place it.
    pub(crate) fn is_only_placed(&self) -> bool {
        self.visible.is_none() && self.material.is_none()
    }
}

/// The `over`s, nested as their paths nest, that the driven layer holds.
#[derive(Default)]
struct OverTree {
    children: BTreeMap<String, OverTree>,
    opinions: String,
}

impl OverTree {
    fn write_into(&self, usda: &mut String, depth: usize) {
        let indent = "    ".repeat(depth);
        for (name, child) in &self.children {
            let _ = writeln!(usda, "{indent}over \"{name}\"\n{indent}{{");
            for line in child.opinions.lines() {
                let _ = writeln!(usda, "{indent}    {line}");
            }
            child.write_into(usda, depth + 1);
            let _ = writeln!(usda, "{indent}}}");
        }
    }
}

/// The driven layer driving `parts` of `stage`, a later part driving the same prim winning over
/// an earlier one. A part the stage defines no prim at, one an added object is, or one whose
/// placement holds a number that is not finite, is refused.
pub(crate) fn usda_of_the_driven_parts(
    parts: &[DrivenPart],
    stage: &usd::Stage,
) -> Result<String, SceneRefusal> {
    let mut root = OverTree::default();
    for part in parts {
        let not_driven = |reason: &str| SceneRefusal::PartNotDriven {
            path: part.path.clone(),
            reason: reason.to_owned(),
        };
        let names: Vec<&str> = part.path.trim_start_matches('/').split('/').collect();
        if names.first() == Some(&ADDED_PRIM_NAME) {
            return Err(not_driven(
                "it is an object a node added; drive it through that node's own pins",
            ));
        }
        let well_formed = sdf::Path::new(&part.path)
            .is_ok_and(|path| path.is_abs() && path.is_prim())
            && names
                .iter()
                .all(|name| sdf::Path::is_valid_identifier(name));
        if !well_formed {
            return Err(SceneRefusal::NoSuchPrim {
                path: part.path.clone(),
            });
        }
        let anchor = is_face_anchor(&defined_prim(stage, &part.path)?)?;
        let mut over = &mut root;
        for name in names {
            over = over.children.entry(name.to_owned()).or_default();
        }
        over.opinions.clear();
        match &part.placement {
            Some(placement) if !is_finite(placement) => return Err(not_driven(NOT_FINITE)),
            Some(placement) if anchor => {
                let _ = write!(over.opinions, "matrix4d {HEAD_TRANSFORM} = ");
                write_matrix4d(&mut over.opinions, placement);
                over.opinions.push('\n');
            }
            Some(placement) => write_transform_opinion(&mut over.opinions, "", placement),
            None => {}
        }
        if let Some(visible) = part.visible {
            let visibility = if visible { "inherited" } else { "invisible" };
            let _ = writeln!(over.opinions, "token visibility = \"{visibility}\"");
        }
        if let Some(material) = &part.material {
            write_material_opinions(&mut over.opinions, "", material);
        }
    }
    let mut usda = format!("{AN_EMPTY_ADDED_LAYER}\n");
    root.write_into(&mut usda, 0);
    Ok(usda)
}
