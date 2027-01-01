// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The box a prim's meshes fill in the prim's own space, before its transform sizes and places it.

use openusd::{gf, usd};

use super::{SceneStage, world_transform};
use crate::scene_drawing::{is_drawn_as_a_mesh, is_invisible, points_of_the_mesh};
use crate::scene_refusal::SceneRefusal;

impl SceneStage {
    /// The box the meshes at and under the prim at `prim_path` fill at rest, in that prim's own
    /// space, or `None` where it draws none. Meshes inside an instance, and those not drawn, are
    /// left out.
    pub fn own_box_of(&self, prim_path: &str) -> Result<Option<gf::Range3d>, SceneRefusal> {
        let stage = self.stage()?;
        let prim = self.defined_prim(prim_path)?;
        let Some(from_the_stage) = world_transform(stage, prim.path())?.inverse() else {
            return Ok(None);
        };
        let mut filled = gf::Range3d::EMPTY;
        let mut not_yet_measured: Vec<usd::Prim> = vec![prim];
        while let Some(mesh) = not_yet_measured.pop() {
            not_yet_measured.extend(mesh.children().map_err(SceneRefusal::stage)?);
            let drawn = mesh
                .type_name()
                .map_err(SceneRefusal::stage)?
                .is_some_and(|type_name| is_drawn_as_a_mesh(type_name.as_str()));
            if !drawn || is_invisible(stage, mesh.path())? {
                continue;
            }
            let to_the_prim = world_transform(stage, mesh.path())? * from_the_stage;
            for point in points_of_the_mesh(&mesh)? {
                let placed = to_the_prim.transform(gf::vec3d(
                    f64::from(point.x),
                    f64::from(point.y),
                    f64::from(point.z),
                ));
                filled = filled.union(gf::Range3d::new(placed, placed));
            }
        }
        Ok((!filled.is_empty()).then_some(filled))
    }
}
