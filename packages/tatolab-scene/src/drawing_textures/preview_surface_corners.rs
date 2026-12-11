// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The corners of the meshes a drawing draws through MaterialX's own Preview Surface, gathered by
//! their material.

use std::collections::BTreeMap;
use std::ops::Range;

use super::SeeThroughCorners;
use crate::scene_drawing::{DrawnMaterial, DrawnMesh, SceneDrawing};

/// The corners of every mesh bound to one Preview Surface translated to MaterialX.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewSurfaceCorners {
    /// The index of the material in the drawing's materials.
    pub material: usize,
    /// The material, each input as it composes now.
    pub drawn: DrawnMaterial,
    /// Each opaque mesh's corners, in the order the meshes are laid out.
    pub opaque: Vec<Range<usize>>,
    /// Each see-through mesh's corners and where it stands, in the order they are laid out.
    pub see_through: Vec<SeeThroughCorners>,
}

/// Note `mesh`'s corners under its material in `gathered` where the material is translated to
/// MaterialX: `see_through` for a mesh laid out see-through, with where it stands, else `corners`.
pub(super) fn note_the_preview_surface_corners(
    gathered: &mut BTreeMap<usize, PreviewSurfaceCorners>,
    drawing: &SceneDrawing,
    mesh: &DrawnMesh,
    corners: &Range<usize>,
    see_through: Option<&SeeThroughCorners>,
) {
    let Some(material) = mesh.material else {
        return;
    };
    let Some(drawn) = drawing.materials.get(material) else {
        return;
    };
    if !drawn.translated_to_materialx() {
        return;
    }
    let noted = gathered
        .entry(material)
        .or_insert_with(|| PreviewSurfaceCorners {
            material,
            drawn: drawn.clone(),
            opaque: Vec::new(),
            see_through: Vec::new(),
        });
    match see_through {
        Some(see_through) => noted.see_through.push(see_through.clone()),
        None => noted.opaque.push(corners.clone()),
    }
}
