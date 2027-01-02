// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The corners of the meshes a drawing draws through MaterialX's own Preview Surface, gathered by
//! their material.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::surface_corners::{CornersDrawn, SurfaceCorners};
use crate::scene_drawing::{DrawnMaterial, DrawnMesh, SceneDrawing};

/// The corners of every mesh bound to one Preview Surface translated to MaterialX, or of every
/// mesh bound to no material.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewSurfaceCorners {
    /// The index of the material in the drawing's materials; `None` for the meshes bound to none.
    pub material: Option<usize>,
    /// The material, each input as it composes now.
    pub drawn: Arc<DrawnMaterial>,
    /// The corners of its meshes.
    pub corners: SurfaceCorners,
}

/// Note `mesh`'s corners, as `corners` says they are drawn, under its material in `gathered` where
/// the material is translated to MaterialX, or under none where it is bound to none.
pub(super) fn note_the_preview_surface_corners(
    gathered: &mut BTreeMap<Option<usize>, PreviewSurfaceCorners>,
    drawing: &SceneDrawing,
    mesh: &DrawnMesh,
    corners: CornersDrawn,
) {
    let material = mesh.material;
    let drawn = match material {
        Some(index) => match drawing.materials.get(index) {
            Some(drawn) if drawn.translated_to_materialx() => Some(drawn),
            _ => return,
        },
        None => None,
    };
    gathered
        .entry(material)
        .or_insert_with(|| PreviewSurfaceCorners {
            material,
            drawn: Arc::new(
                drawn
                    .cloned()
                    .unwrap_or_else(DrawnMaterial::of_a_mesh_bound_to_none),
            ),
            corners: SurfaceCorners::default(),
        })
        .corners
        .note(corners);
}
