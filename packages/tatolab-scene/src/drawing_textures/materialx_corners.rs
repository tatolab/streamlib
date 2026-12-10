// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The corners of the meshes a drawing draws through MaterialX, gathered by their material.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::scene_drawing::{DrawnMaterialX, DrawnMesh, SceneDrawing};

/// The corners of every mesh bound to one material drawn through MaterialX.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialXCorners {
    /// The index of the material in the drawing's materials.
    pub material: usize,
    /// The material prim's path.
    pub path: String,
    /// What it draws through.
    pub materialx: DrawnMaterialX,
    /// Each mesh's corners, in the order the meshes are laid out.
    pub corners: Vec<Range<usize>>,
}

/// Note `corners`, `mesh`'s in the vertices, under its material in `gathered` where the material
/// draws through MaterialX. A see-through mesh is left out: the colour pass blends it over what is
/// behind it, which the MaterialX pass, drawing opaque over the colour pass, would undo.
pub(super) fn note_the_materialx_corners(
    gathered: &mut BTreeMap<usize, MaterialXCorners>,
    drawing: &SceneDrawing,
    mesh: &DrawnMesh,
    corners: &Range<usize>,
) {
    let Some(material) = mesh.material else {
        return;
    };
    let Some(drawn_material) = drawing.materials.get(material) else {
        return;
    };
    let Some(materialx) = &drawn_material.materialx else {
        return;
    };
    gathered
        .entry(material)
        .or_insert_with(|| MaterialXCorners {
            material,
            path: drawn_material.path.clone(),
            materialx: materialx.clone(),
            corners: Vec::new(),
        })
        .corners
        .push(corners.clone());
}
