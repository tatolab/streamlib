// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The materials of a drawing that are drawn alike, taken as one. A prop referenced many times
//! brings its materials along each time, and a renderer draws the surfaces of each apart.

use super::{DrawnMaterial, SceneDrawing};

impl SceneDrawing {
    /// Bind every mesh to the first of the materials drawn as its own is, whatever their paths,
    /// and let go of the rest. The materials at the paths of `told_apart` stay their own, each
    /// drawn with something its prim does not hold, as a live picture.
    pub fn take_the_materials_drawn_alike_as_one(&mut self, told_apart: &[String]) {
        let mut kept: Vec<DrawnMaterial> = Vec::new();
        let mut kept_apart: Vec<bool> = Vec::new();
        let mut kept_at = Vec::with_capacity(self.materials.len());
        for mut material in std::mem::take(&mut self.materials) {
            let is_apart = told_apart.contains(&material.path);
            let alike = kept.iter().zip(&kept_apart).position(|(held, held_apart)| {
                if is_apart || *held_apart {
                    return false;
                }
                // Compared at the path of the one held, which alone may differ.
                let path = std::mem::replace(&mut material.path, held.path.clone());
                let is_alike = *held == material;
                material.path = path;
                is_alike
            });
            kept_at.push(alike.unwrap_or(kept.len()));
            if alike.is_none() {
                kept.push(material);
                kept_apart.push(is_apart);
            }
        }
        self.materials = kept;
        for mesh in &mut self.meshes {
            mesh.material = mesh.material.and_then(|index| kept_at.get(index).copied());
        }
    }
}
