// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The parts of the opened scene that nodes down the scene wire drive, such as a Model node
//! whose Part names an object already there: each an `over` in the added layer that places it,
//! or for a face anchor sets its head transform, and shows or hides it.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use openusd::{sdf, usd};

use super::write_matrix4d;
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
    /// Whether it is drawn.
    pub visible: bool,
}

/// The `over`s, nested as their paths nest, that one layer holds for the parts it drives.
#[derive(Default)]
struct Over {
    children: BTreeMap<String, Over>,
    opinions: String,
}

impl Over {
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

/// The `over`s that drive `parts` on `stage`, a later part driving the same prim winning over an
/// earlier one. A part whose path names no prim is refused.
pub(crate) fn usda_of_the_driven_parts(
    parts: &[DrivenPart],
    stage: &usd::Stage,
) -> Result<String, SceneRefusal> {
    let mut root = Over::default();
    for part in parts {
        let no_such_prim = || SceneRefusal::NoSuchPrim {
            path: part.path.clone(),
        };
        let path = sdf::Path::new(&part.path).map_err(|_| no_such_prim())?;
        let names: Vec<&str> = part.path.trim_start_matches('/').split('/').collect();
        if !path.is_abs()
            || !path.is_prim()
            || path.is_abs_root()
            || !names
                .iter()
                .all(|name| sdf::Path::is_valid_identifier(name))
        {
            return Err(no_such_prim());
        }
        let anchor = is_face_anchor(&stage.prim(path).map_err(SceneRefusal::stage)?)?;
        let mut over = &mut root;
        for name in names {
            over = over.children.entry(name.to_owned()).or_default();
        }
        over.opinions.clear();
        if let Some(placement) = &part.placement {
            let attribute = if anchor {
                HEAD_TRANSFORM
            } else {
                "xformOp:transform"
            };
            let _ = write!(over.opinions, "matrix4d {attribute} = ");
            write_matrix4d(&mut over.opinions, placement);
            over.opinions.push('\n');
            if !anchor {
                over.opinions
                    .push_str("uniform token[] xformOpOrder = [\"xformOp:transform\"]\n");
            }
        }
        let visibility = if part.visible {
            "inherited"
        } else {
            "invisible"
        };
        let _ = writeln!(over.opinions, "token visibility = \"{visibility}\"");
    }
    let mut usda = String::new();
    root.write_into(&mut usda, 0);
    Ok(usda)
}
