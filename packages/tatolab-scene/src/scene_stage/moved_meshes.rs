// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where the meshes under prims a wire only moves stand now, read from the stage without drawing
//! it again.

use std::collections::HashMap;

use openusd::gf::Mat4d;
use openusd::usd;

use super::SceneStage;
use crate::scene_drawing::{DRAWN_TYPES, is_a_transform_operation, world_transform};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::defined_prim;

/// The prim type whose transform places the skinned meshes bound to it, wherever they are.
const SKELETON: &str = "Skeleton";

impl SceneStage {
    /// Each mesh and camera at or under a prim whose transform operation `driven` names, as
    /// `(prim, attribute)`, by its path, with the world transform it composes to now. `None`
    /// where one of those attributes is not a transform operation, or one of those prims is or
    /// holds another prim a drawing reads or a skeleton, which only a drawing of the stage
    /// places.
    pub fn worlds_of_the_moved_prims(
        &self,
        driven: &[(String, String)],
    ) -> Result<Option<HashMap<String, Mat4d>>, SceneRefusal> {
        if !driven
            .iter()
            .all(|(_, attribute)| is_a_transform_operation(attribute))
        {
            return Ok(None);
        }
        let mut worlds = HashMap::new();
        let mut waiting = driven
            .iter()
            .map(|(prim_path, _)| defined_prim(&self.stage, prim_path))
            .collect::<Result<Vec<_>, _>>()?;
        while let Some(prim) = waiting.pop() {
            let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
            match type_name.as_ref().map(|token| token.as_str()) {
                Some("Mesh") => {
                    worlds.insert(
                        prim.path().to_string(),
                        world_transform(&self.stage, prim.path())?,
                    );
                }
                Some("Camera") => {
                    worlds.insert(
                        prim.path().to_string(),
                        world_transform(&self.stage, prim.path())?,
                    );
                }
                Some(SKELETON) => return Ok(None),
                Some(drawn) if DRAWN_TYPES.contains(&drawn) => return Ok(None),
                _ => {}
            }
            waiting.extend(
                prim.filtered_children(usd::PrimPredicate::DEFAULT_PROXIES)
                    .map_err(SceneRefusal::stage)?,
            );
        }
        Ok(Some(worlds))
    }
}
