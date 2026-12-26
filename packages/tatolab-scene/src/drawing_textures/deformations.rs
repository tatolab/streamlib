// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The deformations texture a drawing's blend shapes and skins are laid out in, kept from one
//! drawing to the next while both hold the same.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{FloatTexture, TEXELS_PER_BLEND_SHAPE_POINT, TEXELS_PER_SKINNED_POINT, Texel};
use crate::scene_drawing::{DrawnMesh, SceneDrawing};

/// The deformations texture: every blend shape's offsets and every skinned point's joints and
/// weights, with a number no other one has, the same as the drawing before's when it holds the
/// same, so a reader that uploaded that one need not upload it again.
#[derive(Debug, Clone, PartialEq)]
pub struct Deformations {
    pub texture: FloatTexture,
    pub generation: u64,
    /// The geometry generation of the stage it was laid out from.
    geometry_generation: Option<u64>,
    /// The path of each mesh it holds, in the order they are laid out.
    meshes: Vec<String>,
}

/// How many deformations textures have been laid out, which numbers the next.
static DEFORMATIONS_LAID_OUT: AtomicU64 = AtomicU64::new(0);

impl Deformations {
    /// `texels`, laid out from `drawing`'s geometry, as a deformations texture: `earlier`, or its
    /// number where `drawing`'s meshes or their geometry generation are others, when it holds
    /// them, so the next drawing of the same is not laid out to compare again.
    pub(super) fn of_or_kept(
        texels: &[Texel],
        drawing: &SceneDrawing,
        earlier: Option<Arc<Self>>,
    ) -> Arc<Self> {
        let texture = FloatTexture::of(texels);
        let held_earlier = earlier.filter(|earlier| earlier.texture == texture);
        if let Some(earlier) = &held_earlier
            && earlier.names_the_geometry_of(drawing)
        {
            return Arc::clone(earlier);
        }
        Arc::new(Self {
            texture,
            generation: held_earlier.map_or_else(
                || DEFORMATIONS_LAID_OUT.fetch_add(1, Ordering::Relaxed),
                |earlier| earlier.generation,
            ),
            geometry_generation: drawing.geometry_generation,
            meshes: deformed_meshes(drawing)
                .map(|mesh| mesh.path.clone())
                .collect(),
        })
    }

    /// Whether this holds what `drawing` would lay out: the same meshes of the same geometry
    /// generation. Which meshes inside instances a drawing has room for can change without the
    /// geometry changing.
    pub(super) fn is_laid_out_from(&self, drawing: &SceneDrawing) -> bool {
        drawing.geometry_generation.is_some() && self.names_the_geometry_of(drawing)
    }

    /// Whether this names `drawing`'s geometry generation and deformed meshes.
    fn names_the_geometry_of(&self, drawing: &SceneDrawing) -> bool {
        self.geometry_generation == drawing.geometry_generation
            && self
                .meshes
                .iter()
                .eq(deformed_meshes(drawing).map(|mesh| &mesh.path))
    }
}

/// Each of `drawing`'s meshes that takes texels in the deformations texture, once for all the
/// parts it is drawn in, which follow each other.
fn deformed_meshes(drawing: &SceneDrawing) -> impl Iterator<Item = &DrawnMesh> {
    let mut before: Option<&str> = None;
    drawing
        .meshes
        .iter()
        .filter(move |mesh| before.replace(&mesh.path) != Some(&mesh.path))
        .filter(|mesh| mesh.blend_shapes.is_some() || mesh.skin.is_some())
}

/// How many texels `mesh`'s blend shapes and skin take in the deformations texture.
pub(crate) fn deformation_texels_of(mesh: &DrawnMesh) -> usize {
    mesh.blend_shapes.as_ref().map_or(0, |shapes| {
        shapes.offsets.len() * TEXELS_PER_BLEND_SHAPE_POINT
    }) + mesh.skin.as_ref().map_or(0, |skin| {
        skin.joint_indices.len() * TEXELS_PER_SKINNED_POINT
    })
}

/// How many texels `drawing`'s meshes' blend shapes and skins take in the deformations
/// texture.
pub(crate) fn deformation_texel_count(drawing: &SceneDrawing) -> usize {
    deformed_meshes(drawing).map(deformation_texels_of).sum()
}
