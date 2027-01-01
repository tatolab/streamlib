// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a prim's meshes fill in the prim's own space, before its transform sizes and places it.

use openusd::{gf, usd};

use super::{SceneStage, world_transform};
use crate::scene_drawing::{
    is_drawn_as_a_mesh, is_invisible, points_of_the_mesh, triangles_of_the_mesh,
};
use crate::scene_refusal::SceneRefusal;

impl SceneStage {
    /// The box the meshes at and under the prim at `prim_path` fill at rest, in that prim's own
    /// space, or `None` where it draws none. Meshes inside an instance, and those not drawn, are
    /// left out.
    pub fn own_box_of(&self, prim_path: &str) -> Result<Option<gf::Range3d>, SceneRefusal> {
        let mut filled = gf::Range3d::EMPTY;
        self.for_each_mesh_drawn_under(prim_path, |mesh, to_the_prim| {
            for point in points_of_the_mesh(mesh)? {
                let placed = transformed(to_the_prim, point);
                filled = filled.union(gf::Range3d::new(placed, placed));
            }
            Ok(())
        })?;
        Ok((!filled.is_empty()).then_some(filled))
    }

    /// The corners of the triangles of the same meshes, in the same space.
    pub fn own_triangles_of(&self, prim_path: &str) -> Result<Vec<[gf::Vec3d; 3]>, SceneRefusal> {
        let mut triangles = Vec::new();
        self.for_each_mesh_drawn_under(prim_path, |mesh, to_the_prim| {
            let of_the_mesh = triangles_of_the_mesh(mesh)?.into_iter();
            triangles.extend(
                of_the_mesh.map(|corners| corners.map(|corner| transformed(to_the_prim, corner))),
            );
            Ok(())
        })?;
        Ok(triangles)
    }

    /// Hand `take` each mesh drawn at or under the prim at `prim_path`, and the transform from its
    /// space to that prim's.
    fn for_each_mesh_drawn_under(
        &self,
        prim_path: &str,
        mut take: impl FnMut(&usd::Prim, &gf::Mat4d) -> Result<(), SceneRefusal>,
    ) -> Result<(), SceneRefusal> {
        let stage = self.stage()?;
        let prim = self.defined_prim(prim_path)?;
        let Some(from_the_stage) = world_transform(stage, prim.path())?.inverse() else {
            return Ok(());
        };
        let mut not_yet_looked_at: Vec<usd::Prim> = vec![prim];
        while let Some(mesh) = not_yet_looked_at.pop() {
            not_yet_looked_at.extend(mesh.children().map_err(SceneRefusal::stage)?);
            let drawn = mesh
                .type_name()
                .map_err(SceneRefusal::stage)?
                .is_some_and(|type_name| is_drawn_as_a_mesh(type_name.as_str()));
            if drawn && !is_invisible(stage, mesh.path())? {
                take(
                    &mesh,
                    &(world_transform(stage, mesh.path())? * from_the_stage),
                )?;
            }
        }
        Ok(())
    }
}

fn transformed(by: &gf::Mat4d, point: gf::Vec3f) -> gf::Vec3d {
    by.transform(gf::vec3d(
        f64::from(point.x),
        f64::from(point.y),
        f64::from(point.z),
    ))
}
