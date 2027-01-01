// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where the meshes, lights and cameras under prims a wire or an animation only moves stand now, and
//! how the skeletons and blend shapes it moves are posed, read from the stage without drawing it
//! again.

use std::collections::HashMap;

use openusd::gf::Mat4d;
use openusd::{tf, usd};

use super::SceneStage;
use super::moved_lenses::{MovedLenses, can_be_of_a_lens, only_changes_a_lens};
use super::moved_poses::{MovedPoses, WhatMoves, can_pose, only_poses};
use super::played_animation::{MatrixPlayed, PlayedAnimations};
use crate::drawing_textures::PrimsMoved;
use crate::scene_drawing::{
    BoundGeometry, DRAWN_TYPES, FACE_ANCHOR, HEAD_TRANSFORM, OrderEntry, ancestors_and_self,
    as_it_applies, is_drawn_as_a_mesh, is_invisible, local_transform_in_order, operation_matrix,
    order_of, places_a_prim, world_transform,
};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::defined_prim;

/// The prim types, beside those drawn as a mesh, a move leaves as they are but for where they stand. A dome light's image turns
/// with it.
const PLACED_BY_THEIR_WORLD: [&str; 5] = [
    "Camera",
    "DistantLight",
    "SphereLight",
    "RectLight",
    "DiskLight",
];

/// The prim type that places the skinned meshes bound to it, wherever they are.
const SKELETON: &str = "Skeleton";

/// The prims some wires or an animation move and every prim under them, as they are read once and
/// placed for each picture after.
pub(super) struct MovedPrims {
    /// The attributes that move them, by their prims' paths. These alone are read again.
    moved: HashMap<String, Vec<String>>,
    /// Each prim at or under one of them, each after its parent.
    placed: Vec<PrimToPlace>,
    /// Each skinned mesh one of `placed`, its skeleton at this index, places, by the mesh's path.
    skinned: Vec<(String, usize)>,
    /// The skeletons and blend shapes they pose and weigh.
    poses: MovedPoses,
    /// The cameras' lenses they change.
    lenses: MovedLenses,
}

struct PrimToPlace {
    prim: usd::Prim,
    /// Its path, for one a drawing places by it.
    drawn_as: Option<String>,
    /// Its own transform.
    own: OwnTransform,
    under: PlacedUnder,
}

enum OwnTransform {
    /// It does not move: its transform and whether that drops its parents'.
    Held(Mat4d, bool),
    /// Its operations in the order of its `xformOpOrder`, from the last that drops its parents'
    /// transforms, which the flag says there is.
    Moves(Vec<OwnOperation>, bool),
}

enum OwnOperation {
    /// One that keeps this matrix.
    Held(Mat4d),
    /// One an animation plays or a wire drives, applied inverted where `inverted` says: its matrix is
    /// what is played, else what the stage says of the one of this name.
    Moves {
        name: String,
        inverted: bool,
        played: Option<MatrixPlayed>,
    },
}

impl OwnTransform {
    /// That of `prim`, which `order` lists and the operations `moving` names move, `played` being
    /// those an animation plays.
    fn moving(
        prim: &usd::Prim,
        order: &[tf::Token],
        moving: &[String],
        played: &HashMap<(&str, &str), &MatrixPlayed>,
    ) -> Result<Self, SceneRefusal> {
        let mut resets = false;
        let mut operations = Vec::new();
        for entry in order.iter().map(OrderEntry::of) {
            match entry {
                OrderEntry::Resets => {
                    resets = true;
                    operations.clear();
                }
                OrderEntry::Operation { name, inverted } if moving.iter().any(|of| of == name) => {
                    operations.push(OwnOperation::Moves {
                        name: name.to_owned(),
                        inverted,
                        played: (played.get(&(prim.path().as_str(), name)))
                            .map(|matrix| MatrixPlayed::clone(matrix)),
                    });
                }
                OrderEntry::Operation { name, inverted } => {
                    if let Some(matrix) = operation_matrix(prim, name, None)? {
                        operations.push(OwnOperation::Held(as_it_applies(matrix, inverted)));
                    }
                }
            }
        }
        Ok(Self::Moves(operations, resets))
    }

    /// The transform now of `prim`, whose it is, and whether it drops its parents'.
    fn now(&self, prim: &usd::Prim) -> Result<(Mat4d, bool), SceneRefusal> {
        let (operations, resets) = match self {
            Self::Held(local, resets) => return Ok((*local, *resets)),
            Self::Moves(operations, resets) => (operations, *resets),
        };
        let mut local = Mat4d::IDENTITY;
        for operation in operations {
            let matrix = match operation {
                OwnOperation::Held(matrix) => Some(*matrix),
                OwnOperation::Moves {
                    name,
                    inverted,
                    played,
                } => match played.as_ref().and_then(|matrix| matrix.get()) {
                    Some(matrix) => Some(matrix),
                    None => operation_matrix(prim, name, None)?,
                }
                .map(|matrix| as_it_applies(matrix, *inverted)),
            };
            if let Some(matrix) = matrix {
                local = matrix * local;
            }
        }
        Ok((local, resets))
    }
}

enum PlacedUnder {
    /// The one of `placed` at this index.
    Another(usize),
    /// Prims that do not move, which compose to this.
    TheWorldAbove(Mat4d),
}

impl MovedPrims {
    /// The prims `driven` moves in `stage`, as `played` has them where an animation does, `bound`
    /// holding the meshes drawn, or `None` where one is or holds something only a drawing of the
    /// stage places.
    fn of(
        stage: &usd::Stage,
        driven: &[(String, String)],
        played: &PlayedAnimations,
        bound: &BoundGeometry,
    ) -> Result<Option<Self>, SceneRefusal> {
        let mut moved: HashMap<String, Vec<String>> = HashMap::new();
        for (path, attribute) in driven {
            moved
                .entry(path.clone())
                .or_default()
                .push(attribute.clone());
        }
        let matrices = played.matrices();
        let skeletons_of_the_skinned: HashMap<&str, &str> = bound.skinned_meshes().collect();
        let mut skeletons: HashMap<String, usize> = HashMap::new();
        let mut placed = Vec::new();
        let mut waiting = Vec::new();
        let mut cameras_whose_lens_moves = Vec::new();
        let places = |names: &Vec<String>| names.iter().any(|name| places_a_prim(name));
        for (path, attributes) in &moved {
            let prim = defined_prim(stage, path)?;
            let mut changes_a_lens = false;
            for attribute in attributes {
                if places_a_prim(attribute) || only_poses(&prim, attribute)? {
                    continue;
                }
                if !only_changes_a_lens(&prim, attribute)? {
                    return Ok(None);
                }
                changes_a_lens = true;
            }
            if changes_a_lens {
                cameras_whose_lens_moves.push(prim.clone());
            }
            if !places(attributes) {
                continue;
            }
            // One under another that moves is reached from that.
            if (ancestors_and_self(prim.path()).skip(1))
                .any(|at| moved.get(at.as_str()).is_some_and(places))
            {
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
                // Its skeleton places it instead.
                Some(_) if skeletons_of_the_skinned.contains_key(prim.path().as_str()) => None,
                Some(name) if is_drawn_as_a_mesh(name) || PLACED_BY_THEIR_WORLD.contains(&name) => {
                    Some(prim.path().to_string())
                }
                Some(SKELETON) => {
                    skeletons.insert(prim.path().to_string(), placed.len());
                    None
                }
                Some(FACE_ANCHOR) => return Ok(None),
                Some(name) if DRAWN_TYPES.contains(&name) && !is_invisible(stage, prim.path())? => {
                    return Ok(None);
                }
                _ => None,
            };
            let order = order_of(&prim)?;
            let own = match moved.get(prim.path().as_str()) {
                Some(moving) => OwnTransform::moving(&prim, &order, moving, &matrices)?,
                None => {
                    let (local, resets) = local_transform_in_order(&prim, &order, None)?;
                    OwnTransform::Held(local, resets)
                }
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
                own,
                under,
            });
        }
        let skinned = (skeletons_of_the_skinned.iter())
            .filter_map(|(mesh, skeleton)| Some(((*mesh).to_owned(), *skeletons.get(*skeleton)?)))
            .collect();
        let what_moves = WhatMoves {
            moved: &moved,
            played: &played.values(),
        };
        let poses = MovedPoses::of(stage, bound, &what_moves)?;
        let lenses = MovedLenses::of(&cameras_whose_lens_moves, &what_moves)?;
        Ok(Some(Self {
            moved,
            placed,
            skinned,
            poses,
            lenses,
        }))
    }

    /// Whether `attribute` of the prim at `path` is one that moves them.
    fn are_moved_by(&self, path: &str, attribute: &str) -> bool {
        (self.moved.get(path)).is_some_and(|moving| moving.iter().any(|of| of == attribute))
    }

    /// The world transform of each a drawing places by it, by its path.
    fn worlds(&self) -> Result<HashMap<String, Mat4d>, SceneRefusal> {
        let mut worlds: Vec<Mat4d> = Vec::with_capacity(self.placed.len());
        let mut by_path = HashMap::new();
        for each in &self.placed {
            let (local, resets) = each.own.now(&each.prim)?;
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
        for (mesh, skeleton) in &self.skinned {
            by_path.insert(mesh.clone(), worlds[*skeleton]);
        }
        Ok(by_path)
    }
}

impl SceneStage {
    /// Where each mesh, light and camera stands now that is at or under a prim `driven` names, as
    /// `(prim, attribute)`, a transform operation of, or the order of those; a skinned mesh where
    /// its skeleton does; how each
    /// skeleton a joint or an animation `driven` names moves poses its meshes; and how much each
    /// blend shape weighs of the meshes `driven` weighs any of; and the lens of each camera `driven`
    /// changes it of. Those that moved with these before
    /// may be among them. `None` where one of those attributes does something else, or one of those
    /// prims is or holds a face anchor, or a dome light or another prim a drawing draws, which only
    /// a drawing of the stage places.
    pub fn prims_moved(
        &self,
        driven: &[(String, String)],
    ) -> Result<Option<PrimsMoved>, SceneRefusal> {
        if !(driven.iter()).all(|(_, attribute)| {
            places_a_prim(attribute) || can_pose(attribute) || can_be_of_a_lens(attribute)
        }) {
            return Ok(None);
        }
        let mut kept = self.moved_prims.borrow_mut();
        // Those that moved for a picture before and rest in this one are read with the others.
        let holds_them_all = |kept: &MovedPrims| {
            (driven.iter()).all(|(path, attribute)| kept.are_moved_by(path, attribute))
        };
        if !kept.as_ref().is_some_and(holds_them_all) {
            let stage = self.stage()?;
            let played = self.played_animations.borrow();
            *kept = MovedPrims::of(stage, driven, &played, &self.bound_geometry.borrow())?;
        }
        let Some(moved) = &*kept else {
            return Ok(None);
        };
        Ok(Some(PrimsMoved {
            worlds: moved.worlds()?,
            joints: moved.poses.joints()?,
            weights: moved.poses.weights()?,
            lenses: moved.lenses.now()?,
        }))
    }

    /// Read the prims that move again, after an edit that may add, take or place any prim.
    pub(super) fn forget_the_moved_prims(&self) {
        self.moved_prims.replace(None);
    }

    /// Read the prims that move again where setting `attribute` of the prim at `prim_path` places,
    /// poses or weighs one that is not among them.
    pub(super) fn note_a_value_set(&self, prim_path: &str, attribute: &str) {
        let moves = places_a_prim(attribute)
            || attribute == HEAD_TRANSFORM
            || can_pose(attribute)
            || can_be_of_a_lens(attribute);
        let is_read_again = |kept: &MovedPrims| kept.are_moved_by(prim_path, attribute);
        if moves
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
