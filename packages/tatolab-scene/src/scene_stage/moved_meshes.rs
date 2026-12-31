// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where the meshes, lights and cameras under prims a wire only moves stand now, read from the stage without drawing
//! it again.

use std::collections::{HashMap, HashSet};

use openusd::gf::Mat4d;
use openusd::{tf, usd};

use super::SceneStage;
use crate::scene_drawing::{
    DRAWN_TYPES, FACE_ANCHOR, HEAD_TRANSFORM, ancestors_and_self, is_a_transform_operation,
    local_transform_in_order, order_of, world_transform,
};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::defined_prim;

/// The prim types a move leaves as they are but for where they stand. A dome light's image turns
/// with it.
const PLACED_BY_THEIR_WORLD: [&str; 6] = [
    "Mesh",
    "Camera",
    "DistantLight",
    "SphereLight",
    "RectLight",
    "DiskLight",
];

/// The prim types that place others by more than their own transform: a skeleton the skinned
/// meshes bound to it, wherever they are, and a face anchor what it holds.
const ONLY_A_DRAWING_PLACES: [&str; 2] = ["Skeleton", FACE_ANCHOR];

/// The prims some wires or an animation move and every prim under them, as they are read once and
/// placed for each picture after.
pub(super) struct MovedPrims {
    /// The paths of the prims that move, whose own transforms alone are read again.
    moved: HashSet<String>,
    /// Each prim at or under one of them, each after its parent.
    placed: Vec<PrimToPlace>,
}

struct PrimToPlace {
    prim: usd::Prim,
    /// Its path, for one a drawing places by it.
    drawn_as: Option<String>,
    /// Its `xformOpOrder`.
    order: Vec<tf::Token>,
    /// Its own transform and whether that drops its parents', kept where it does not move.
    held: Option<(Mat4d, bool)>,
    under: PlacedUnder,
}

enum PlacedUnder {
    /// The one of `placed` at this index.
    Another(usize),
    /// Prims that do not move, which compose to this.
    TheWorldAbove(Mat4d),
}

impl MovedPrims {
    /// The prims `driven` moves in `stage`, or `None` where one is or holds something only a
    /// drawing of the stage places.
    fn of(stage: &usd::Stage, driven: &[(String, String)]) -> Result<Option<Self>, SceneRefusal> {
        let moved: HashSet<String> = driven.iter().map(|(path, _)| path.clone()).collect();
        let mut placed = Vec::new();
        let mut waiting = Vec::new();
        for path in &moved {
            let prim = defined_prim(stage, path)?;
            // One under another that moves is reached from that.
            if (ancestors_and_self(prim.path()).skip(1)).any(|at| moved.contains(at.as_str())) {
                continue;
            }
            let above = match prim.path().parent().filter(|parent| !parent.is_abs_root()) {
                Some(parent) => world_transform(stage, &parent)?,
                None => Mat4d::IDENTITY,
            };
            waiting.push((prim, PlacedUnder::TheWorldAbove(above)));
        }
        while let Some((prim, under)) = waiting.pop() {
            let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
            let drawn_as = match type_name.as_ref().map(tf::Token::as_str) {
                Some(name) if PLACED_BY_THEIR_WORLD.contains(&name) => {
                    Some(prim.path().to_string())
                }
                Some(name) if ONLY_A_DRAWING_PLACES.contains(&name) => return Ok(None),
                Some(name) if DRAWN_TYPES.contains(&name) => return Ok(None),
                _ => None,
            };
            let order = order_of(&prim)?;
            let held = if moved.contains(prim.path().as_str()) {
                None
            } else {
                Some(local_transform_in_order(&prim, &order, None)?)
            };
            for child in prim
                .filtered_children(usd::PrimPredicate::DEFAULT_PROXIES)
                .map_err(SceneRefusal::stage)?
            {
                waiting.push((child, PlacedUnder::Another(placed.len())));
            }
            placed.push(PrimToPlace {
                prim,
                drawn_as,
                order,
                held,
                under,
            });
        }
        Ok(Some(Self { moved, placed }))
    }

    /// Whether these are what `driven` moves.
    fn are_moved_by(&self, driven: &[(String, String)]) -> bool {
        let paths: HashSet<&str> = driven.iter().map(|(path, _)| path.as_str()).collect();
        paths.len() == self.moved.len() && paths.iter().all(|path| self.moved.contains(*path))
    }

    /// The world transform of each a drawing places by it, by its path.
    fn worlds(&self) -> Result<HashMap<String, Mat4d>, SceneRefusal> {
        let mut worlds: Vec<Mat4d> = Vec::with_capacity(self.placed.len());
        let mut by_path = HashMap::new();
        for each in &self.placed {
            let (local, resets) = match each.held {
                Some(held) => held,
                None => local_transform_in_order(&each.prim, &each.order, None)?,
            };
            let world = match each.under {
                _ if resets => local,
                PlacedUnder::Another(index) => local * worlds[index],
                PlacedUnder::TheWorldAbove(above) => local * above,
            };
            if let Some(path) = &each.drawn_as {
                by_path.insert(path.clone(), world);
            }
            worlds.push(world);
        }
        Ok(by_path)
    }
}

impl SceneStage {
    /// Each mesh, light and camera at or under a prim whose transform operation `driven` names,
    /// as `(prim, attribute)`, by its path, with the world transform it composes to now. `None`
    /// where one of those attributes is not a transform operation, or one of those prims is or
    /// holds a dome light, a skeleton, a face anchor or another prim a drawing reads, which only
    /// a drawing of the stage places.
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
        let mut kept = self.moved_prims.borrow_mut();
        if !kept.as_ref().is_some_and(|kept| kept.are_moved_by(driven)) {
            *kept = MovedPrims::of(&self.stage, driven)?;
        }
        kept.as_ref().map(MovedPrims::worlds).transpose()
    }

    /// Read the prims that move again, after an edit that may add, take or place any prim.
    pub(super) fn forget_the_moved_prims(&self) {
        self.moved_prims.replace(None);
    }

    /// Read the prims that move again where setting `attribute` of the prim at `prim_path` places
    /// one that is not among them.
    pub(super) fn note_a_value_set(&self, prim_path: &str, attribute: &str) {
        let places = is_a_transform_operation(attribute) || attribute == HEAD_TRANSFORM;
        let is_read_again = |kept: &MovedPrims| kept.moved.contains(prim_path);
        if places
            && !self
                .moved_prims
                .borrow()
                .as_ref()
                .is_some_and(is_read_again)
        {
            self.forget_the_moved_prims();
        }
    }
}
