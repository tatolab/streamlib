// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The deformations texture a drawing's blend shapes and skins are laid out in, and after them the
//! second texture coordinates of the few meshes whose materials read a second set, kept from one
//! drawing to the next while both hold the same.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::displaced_surfaces::{MOST_DISPLACED_TRIANGLES, heights_moving};
use super::drawn_grid_kind::DrawnGridKind;
use super::{
    FloatTexture, TEXELS_PER_BLEND_SHAPE_POINT, TEXELS_PER_SKINNED_POINT, Texel,
    second_coordinate_texels_of,
};
use crate::scene_drawing::{DrawnMesh, SceneDrawing};

/// The deformations texture: every blend shape's offsets and every skinned point's joints and
/// weights, then the second texture coordinates, with a number no other one has, the same as the
/// drawing before's when it holds the same, so a reader that uploaded that one need not upload it
/// again.
#[derive(Debug, Clone, PartialEq)]
pub struct Deformations {
    pub texture: FloatTexture,
    pub generation: u64,
    /// The geometry generation of the stage it was laid out from.
    geometry_generation: Option<u64>,
    /// The path of each mesh it holds, in the order they are laid out.
    meshes: Vec<String>,
    /// The second texture coordinates it holds, as the vertices they belong to laid them out.
    second_coordinates: Arc<[Texel]>,
}

/// How many deformations textures have been laid out, which numbers the next.
static DEFORMATIONS_LAID_OUT: AtomicU64 = AtomicU64::new(0);

impl Deformations {
    /// `texels`, laid out from `drawing`'s geometry and ending in `second_coordinates`, as a
    /// deformations texture: `earlier`, or its number where `drawing`'s meshes or their geometry
    /// generation are others, when it holds them, so the next drawing of the same is not laid out
    /// to compare again.
    pub(super) fn of_or_kept(
        texels: &[Texel],
        drawing: &SceneDrawing,
        second_coordinates: &Arc<[Texel]>,
        earlier: Option<Arc<Self>>,
    ) -> Arc<Self> {
        let texture = FloatTexture::of(texels);
        let held_earlier = earlier.filter(|earlier| earlier.texture == texture);
        if let Some(earlier) = &held_earlier
            && earlier.names_the_geometry_of(drawing)
            && earlier.holds_second_coordinates(second_coordinates)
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
            second_coordinates: Arc::clone(second_coordinates),
        })
    }

    /// Whether this holds what `drawing` would lay out: the same meshes of the same geometry
    /// generation, and the same `second_coordinates`. Which meshes inside instances a drawing has
    /// room for can change without the geometry changing.
    pub(super) fn is_laid_out_from(
        &self,
        drawing: &SceneDrawing,
        second_coordinates: &Arc<[Texel]>,
    ) -> bool {
        drawing.geometry_generation.is_some()
            && self.names_the_geometry_of(drawing)
            && self.holds_second_coordinates(second_coordinates)
    }

    fn holds_second_coordinates(&self, second_coordinates: &Arc<[Texel]>) -> bool {
        Arc::ptr_eq(&self.second_coordinates, second_coordinates)
            || self.second_coordinates == *second_coordinates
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

/// The most texels the corners height maps add take, of those read at a second set.
pub(crate) const MOST_TEXELS_OF_DIVIDED_SECOND_COORDINATES: usize =
    (MOST_DISPLACED_TRIANGLES * 3).div_ceil(2);

/// Whether a height map divides `mesh`, one of `drawing`'s read at a second set of coordinates.
pub(crate) fn divides_second_coordinates(drawing: &SceneDrawing, mesh: &DrawnMesh) -> bool {
    mesh.second_texture_coordinates.is_some()
        && heights_moving(drawing, mesh, DrawnGridKind::Mesh).is_some()
}

/// The most texels `drawing`'s meshes' blend shapes, skins and second texture coordinates take in
/// the deformations texture, with the corners height maps add to those read at a second set.
pub(crate) fn deformation_texel_count(drawing: &SceneDrawing) -> usize {
    let second_coordinates = drawing
        .meshes
        .iter()
        .map(|mesh| second_coordinate_texels_of(drawing, mesh));
    let added_by_height_maps =
        if (drawing.meshes.iter()).any(|mesh| divides_second_coordinates(drawing, mesh)) {
            MOST_TEXELS_OF_DIVIDED_SECOND_COORDINATES
        } else {
            0
        };
    deformed_meshes(drawing)
        .map(deformation_texels_of)
        .chain(second_coordinates)
        .sum::<usize>()
        + added_by_height_maps
}
