// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a stage's drawings keep of its meshes' geometry from one to the next.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::mesh_parts::MeshParts;
use super::{CornersReadFor, DrawnBlendShapes, DrawnSkin, MeshTriangles};

/// Each mesh's geometry, read once while the stage's geometry stays the same: its triangles, by
/// the mesh's path, or its prototype's for one inside an instance, and what its corners take from
/// its material, and its blend shapes' and skin's, by its path. A drawing then only places, weighs
/// and poses them.
#[derive(Debug, Default)]
pub struct BoundGeometry {
    /// The stage's geometry generation the meshes' were read at.
    generation: u64,
    /// The parts each mesh is drawn in, by its path, or its prototype's for one inside an
    /// instance.
    pub(super) parts: HashMap<String, Arc<MeshParts>>,
    /// The triangles of each part of each mesh, `None` for one with no faces.
    pub(super) triangles: HashMap<(String, CornersReadFor), Vec<Option<MeshTriangles>>>,
    /// The keys of `triangles` under a placed normal map the drawing being made has read. It lets go
    /// of the others, so a normal map turned every frame leaves no triangles behind.
    pub(super) read_under_placed_normal_maps: HashSet<(String, CornersReadFor)>,
    pub(super) meshes: HashMap<String, (Option<DrawnBlendShapes>, Option<DrawnSkin>)>,
    /// How many deformation texels each mesh inside an instance a drawing left out takes, by its
    /// path, so one with no room for them reads no blend shapes or skin again to leave it out.
    pub(super) deformation_texels_of_each_left_out: HashMap<String, usize>,
}

impl BoundGeometry {
    /// Begin a drawing of the geometry of `generation`, letting go of any other's.
    pub(super) fn begin_a_drawing_of(&mut self, generation: u64) {
        if self.generation != generation {
            *self = Self {
                generation,
                ..Self::default()
            };
        }
        self.read_under_placed_normal_maps.clear();
    }

    /// Let go of the triangles held under a placed normal map that the drawing just made read none
    /// of.
    pub(super) fn let_go_of_normal_maps_turned_away(&mut self) {
        let read = &self.read_under_placed_normal_maps;
        self.triangles
            .retain(|key, _| !key.1.turns_with_the_normal_map() || read.contains(key));
    }

    /// Each mesh a skin moves and the skeleton it is bound to, by their paths.
    pub(crate) fn skinned_meshes(&self) -> impl Iterator<Item = (&str, &str)> {
        (self.meshes.iter())
            .filter_map(|(mesh, (_, skin))| Some((mesh.as_str(), skin.as_ref()?.skeleton.as_str())))
    }

    /// Each mesh with blend shapes, by its path, and their names.
    pub(crate) fn meshes_with_blend_shapes(&self) -> impl Iterator<Item = (&str, &[String])> {
        (self.meshes.iter())
            .filter_map(|(mesh, (shapes, _))| Some((mesh.as_str(), &*shapes.as_ref()?.names)))
    }
}
