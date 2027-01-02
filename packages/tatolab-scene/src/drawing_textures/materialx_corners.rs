// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The corners of the meshes a drawing draws through MaterialX, gathered by their material.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::surface_corners::{CornersDrawn, SurfaceCorners};
use crate::scene_drawing::{DrawnMaterialX, DrawnMesh, SceneDrawing};

/// The corners of every mesh bound to one material drawn through MaterialX.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialXCorners {
    /// The index of the material in the drawing's materials.
    pub material: usize,
    /// The material prim's path.
    pub path: String,
    /// What it draws through.
    pub materialx: Arc<DrawnMaterialX>,
    /// The corners of its meshes.
    pub corners: SurfaceCorners,
}

/// Note `mesh`'s corners, as `corners` says they are drawn, under its material in `gathered` where
/// the material names a MaterialX document.
pub(super) fn note_the_materialx_corners(
    gathered: &mut BTreeMap<usize, MaterialXCorners>,
    drawing: &SceneDrawing,
    mesh: &DrawnMesh,
    corners: CornersDrawn,
) {
    let Some(material) = mesh.material else {
        return;
    };
    let Some(drawn_material) = drawing.materials.get(material) else {
        return;
    };
    let Some(materialx) = drawn_material.materialx() else {
        return;
    };
    gathered
        .entry(material)
        .or_insert_with(|| MaterialXCorners {
            material,
            path: drawn_material.path.clone(),
            materialx: Arc::new(materialx.clone()),
            corners: SurfaceCorners::default(),
        })
        .corners
        .note(corners);
}
