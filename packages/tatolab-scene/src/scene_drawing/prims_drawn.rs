// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which prims of a stage a renderer draws something of.

use openusd::{sdf, tf, usd};

use super::{DRAWN_TYPES, FACE_ANCHOR, drawn_meshes::is_invisible, is_drawn_as_a_mesh};
use crate::scene_refusal::SceneRefusal;

/// One prim a renderer draws something of, or a face anchor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrimDrawn {
    pub(crate) path: sdf::Path,
    pub(crate) type_name: String,
}

/// Each defined, active and visible prim of `stage` of a type a renderer draws, those inside
/// instances included, and each face anchor, in the stage's prim order.
pub(crate) fn prims_drawn(stage: &usd::Stage) -> Result<Vec<PrimDrawn>, SceneRefusal> {
    let mut paths = Vec::new();
    stage
        .traverse(usd::PrimPredicate::DEFAULT_PROXIES, |path| {
            paths.push(path.clone())
        })
        .map_err(SceneRefusal::stage)?;
    let mut drawn = Vec::new();
    for path in paths {
        let type_name = (stage.prim(path.clone()).map_err(SceneRefusal::stage)?)
            .type_name()
            .map_err(SceneRefusal::stage)?;
        let type_name = type_name
            .as_ref()
            .map(tf::Token::as_str)
            .unwrap_or_default();
        // A prim of a type nothing draws, such as a character's many blend shapes, is passed
        // over before its visibility is looked up through every prim above it.
        let is_drawn = is_drawn_as_a_mesh(type_name) || DRAWN_TYPES.contains(&type_name);
        if type_name == FACE_ANCHOR || (is_drawn && !is_invisible(stage, &path)?) {
            let type_name = type_name.to_owned();
            drawn.push(PrimDrawn { path, type_name });
        }
    }
    Ok(drawn)
}
