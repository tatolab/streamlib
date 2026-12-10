// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The corners of the meshes a drawing draws through MaterialX, gathered by their material.

use std::ops::Range;

use crate::scene_drawing::{DrawnMesh, SceneDrawing};

/// The corners of every mesh bound to one material drawn through MaterialX.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialXCorners {
    /// The index of the material in the drawing's materials.
    pub material: usize,
    /// The material prim's path.
    pub path: String,
    /// What it draws through.
    pub materialx: crate::scene_drawing::DrawnMaterialX,
    /// Each mesh's corners, in the order the meshes are laid out.
    pub corners: Vec<Range<usize>>,
}

/// Note `corners`, `mesh`'s in the vertices, under its material in `gathered` where the material
/// draws through MaterialX.
pub(super) fn note_the_materialx_corners(
    gathered: &mut Vec<MaterialXCorners>,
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
    match gathered.iter_mut().find(|drawn| drawn.material == material) {
        Some(drawn) => drawn.corners.push(corners.clone()),
        None => gathered.push(MaterialXCorners {
            material,
            path: drawn_material.path.clone(),
            materialx: materialx.clone(),
            corners: vec![corners.clone()],
        }),
    }
}
