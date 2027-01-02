// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where the meshes, lights and cameras under prims a wire or an animation only moves stand now, and
//! how the skeletons and blend shapes it moves are posed, read from the stage without drawing it
//! again.

use std::collections::HashMap;

use openusd::gf::Mat4d;
use openusd::{sdf, tf, usd};

use super::SceneStage;
use super::drawn_prims::DrawnPrims;
use super::moved_lenses::{MovedLenses, can_be_of_a_lens, only_changes_a_lens};
use super::moved_poses::{MovedPoses, WhatMoves, can_pose, only_poses};
use super::places_waiting::PlacesWaiting;
use super::played_animation::{MatrixPlayed, PlayedAnimations};
use crate::drawing_textures::{LightShining, LightsShining, PrimsMoved};
use crate::scene_drawing::lights_and_camera::{
    LIGHTS_THAT_SHINE_ALONE, LightValues, drawn_light, says_how_a_light_shines,
};
use crate::scene_drawing::{
    BoundGeometry, HEAD_TRANSFORM, OrderEntry, PrimDrawn, VISIBILITY, ancestors_and_self,
    as_it_applies, is_at_or_under, is_drawn_as_a_mesh, is_invisible, local_transform_in_order,
    operation_matrix, places_a_prim, world_transform,
};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::{ADDED_LIGHTS_PRIM_NAME, defined_prim, is_under_the_prim_of};

/// Whether a move of a prim of the type `type_name` leaves it as it is but for where it stands. A
/// dome light's image turns with it.
fn is_placed_by_its_world(type_name: &str) -> bool {
    is_drawn_as_a_mesh(type_name)
        || type_name == "Camera"
        || LIGHTS_THAT_SHINE_ALONE.contains(&type_name)
}

/// Whether `attribute` of the prim at `path`, where that is a light, is of the light alone: it says how it
/// shines, or anything of one a Light node added, which has nothing under it.
fn is_of_a_light_alone(path: &str, attribute: &str) -> bool {
    says_how_a_light_shines(attribute) || is_under_the_prim_of(path, ADDED_LIGHTS_PRIM_NAME)
}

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
    /// Each mesh and light at or under a prim an override layer hides or shows.
    hidden_or_shown: Vec<sdf::Path>,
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

/// The prims to place, as they are found under those that move.
struct PrimsToPlace<'a> {
    stage: &'a usd::Stage,
    moved: &'a HashMap<String, Vec<String>>,
    waiting: &'a PlacesWaiting,
    matrices: &'a HashMap<(&'a str, &'a str), &'a MatrixPlayed>,
    placed: Vec<PrimToPlace>,
    /// Where in `placed` the prim at each path is.
    index_of_each: HashMap<sdf::Path, usize>,
}

impl PrimsToPlace<'_> {
    fn add(&mut self, path: sdf::Path, under: PlacedUnder) -> Result<usize, SceneRefusal> {
        let prim = (self.stage.prim(path.clone())).map_err(SceneRefusal::stage)?;
        let order = self.waiting.order_of(&prim)?;
        let own = match self.moved.get(path.as_str()) {
            Some(moving) => OwnTransform::moving(&prim, &order, moving, self.matrices)?,
            None => {
                let (local, resets) = local_transform_in_order(&prim, &order, None)?;
                OwnTransform::Held(local, resets)
            }
        };
        let index = self.placed.len();
        self.placed.push(PrimToPlace {
            prim,
            drawn_as: None,
            own,
            under,
        });
        self.index_of_each.insert(path, index);
        Ok(index)
    }

    /// Where in `placed` the prim at `path` is, added with each above it that is not there yet;
    /// `None` for one under none of them.
    fn index_of(&mut self, path: &sdf::Path) -> Result<Option<usize>, SceneRefusal> {
        let mut to_add = Vec::new();
        for at in ancestors_and_self(path) {
            if let Some(&found) = self.index_of_each.get(&at) {
                return (to_add.into_iter().rev())
                    .try_fold(found, |above, at| self.add(at, PlacedUnder::Another(above)))
                    .map(Some);
            }
            to_add.push(at);
        }
        Ok(None)
    }
}

enum PlacedUnder {
    /// The one of `placed` at this index.
    Another(usize),
    /// Prims that do not move, which compose to this.
    TheWorldAbove(Mat4d),
}

impl MovedPrims {
    /// The prims of `stage` that `driven` moves and those `waiting` places, each where an animation
    /// being `played` or `waiting` has it. Under them are found those `drawn`, whose meshes `bound`
    /// holds the skins of. `None` where one of them is something only a drawing of the stage
    /// places.
    fn of(
        stage: &usd::Stage,
        driven: &[(&str, &str)],
        played: &PlayedAnimations,
        waiting: &PlacesWaiting,
        bound: &BoundGeometry,
        drawn: &DrawnPrims,
    ) -> Result<Option<Self>, SceneRefusal> {
        let mut moved: HashMap<String, Vec<String>> = HashMap::new();
        for (path, attribute) in (driven.iter().copied()).chain(waiting.attributes()) {
            let attributes = moved.entry(path.to_owned()).or_default();
            if !attributes.iter().any(|named| named == attribute) {
                attributes.push(attribute.to_owned());
            }
        }
        let mut matrices = played.matrices();
        matrices.extend(waiting.matrices());
        let skeletons_of_the_skinned: HashMap<&str, &str> = bound.skinned_meshes().collect();
        let mut to_place = PrimsToPlace {
            stage,
            moved: &moved,
            waiting,
            matrices: &matrices,
            placed: Vec::new(),
            index_of_each: HashMap::new(),
        };
        let mut topmost = Vec::new();
        let mut cameras_whose_lens_moves = Vec::new();
        let places = |names: &Vec<String>| names.iter().any(|name| places_a_prim(name));
        for (path, attributes) in &moved {
            let prim = defined_prim(stage, path)?;
            let mut changes_a_lens = false;
            for attribute in attributes {
                if places_a_prim(attribute) || only_poses(&prim, attribute)? {
                    continue;
                }
                if attribute == VISIBILITY && waiting.hides_or_shows(path) {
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
            to_place.add(prim.path().clone(), PlacedUnder::TheWorldAbove(above))?;
            topmost.push(path.as_str());
        }
        for PrimDrawn { path, type_name } in topmost.iter().flat_map(|top| drawn.at_or_under(top)) {
            // Its skeleton places it instead.
            if skeletons_of_the_skinned.contains_key(path.as_str()) {
                continue;
            }
            if !is_placed_by_its_world(type_name) {
                return Ok(None);
            }
            if let Some(index) = to_place.index_of(path)? {
                to_place.placed[index].drawn_as = Some(path.to_string());
            }
        }
        let mut skinned = Vec::new();
        for (mesh, skeleton) in skeletons_of_the_skinned {
            if topmost.iter().any(|top| is_at_or_under(skeleton, top))
                && let Some(index) =
                    to_place.index_of(&sdf::Path::new(skeleton).map_err(SceneRefusal::stage)?)?
            {
                skinned.push((mesh.to_owned(), index));
            }
        }
        let mut hidden_or_shown = Vec::new();
        for PrimDrawn { path, type_name } in
            (waiting.hidden_or_shown()).flat_map(|top| drawn.at_or_under(top))
        {
            // A camera shown no more may be the one the scene is seen through.
            if type_name == "Camera" || !is_placed_by_its_world(type_name) {
                return Ok(None);
            }
            hidden_or_shown.push(path.clone());
        }
        let placed = to_place.placed;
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
            hidden_or_shown,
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
    /// its skeleton does; how each skeleton a joint or an animation `driven` names moves poses its
    /// meshes; how much each blend shape weighs of the meshes `driven` weighs any of; and the lens
    /// of each camera `driven` changes it of; and whether each mesh and light is hidden that is at or under a
    /// prim `driven` names the visibility of, where the stage has yet to take that in; and each light
    /// `driven` changes how it shines. Those that moved with these before may be among them.
    /// `None` where one of those attributes does something else, or one of those prims is or holds a face anchor, or a dome light or another prim a drawing draws, which only
    /// a drawing of the stage places.
    pub fn prims_moved(
        &self,
        driven: &[(String, String)],
    ) -> Result<Option<PrimsMoved>, SceneRefusal> {
        let Some(shining) = self.lights_that_shine_otherwise(driven)? else {
            return Ok(None);
        };
        let driven: Vec<(&str, &str)> = (driven.iter())
            .map(|(path, attribute)| (path.as_str(), attribute.as_str()))
            .filter(|(path, attribute)| !is_of_a_light_alone(path, attribute))
            .collect();
        if driven.is_empty() && !shining.is_empty() {
            return Ok(Some(PrimsMoved {
                shining,
                ..PrimsMoved::default()
            }));
        }
        if !(driven.iter()).all(|(_, attribute)| {
            places_a_prim(attribute)
                || can_pose(attribute)
                || can_be_of_a_lens(attribute)
                || *attribute == VISIBILITY
        }) {
            return Ok(None);
        }
        // Those that moved for a picture before and rest in this one are read with the others.
        let holds_them_all = |kept: &MovedPrims| {
            (driven.iter()).all(|(path, attribute)| kept.are_moved_by(path, attribute))
        };
        let are_kept = (self.moved_prims.borrow().as_ref()).is_some_and(holds_them_all);
        if !are_kept {
            // Read only here, as the stage takes in what an animation plays to be read.
            let stage = self.stage_to_place(driven.iter().map(|(path, _)| *path))?;
            let played = self.played_animations.borrow();
            let waiting = self.places_waiting.borrow();
            let bound = self.bound_geometry.borrow();
            let drawn = self.drawn_prims_of(stage)?;
            let moved = MovedPrims::of(stage, &driven, &played, &waiting, &bound, &drawn)?;
            self.moved_prims.replace(moved);
        }
        let kept = self.moved_prims.borrow();
        let Some(moved) = &*kept else {
            return Ok(None);
        };
        let waiting = self.places_waiting.borrow();
        let hidden = (moved.hidden_or_shown.iter())
            .map(|path| (path.to_string(), waiting.hides(path)))
            .collect();
        Ok(Some(PrimsMoved {
            hidden,
            worlds: moved.worlds()?,
            joints: moved.poses.joints()?,
            weights: moved.poses.weights()?,
            lenses: moved.lenses.now()?,
            shining,
        }))
    }

    /// Each light `driven` names, as `(prim, attribute)`, with an attribute that says how it shines, or any of one a
    /// Light node added, as the stage has it now but for its image, and whether it is hidden.
    /// `None` where a prim so named is no light a drawing can have shine otherwise alone: a dome's
    /// image is laid out with it, and a light others compose has them shine otherwise too.
    fn lights_that_shine_otherwise(
        &self,
        driven: &[(String, String)],
    ) -> Result<Option<LightsShining>, SceneRefusal> {
        let mut shining = HashMap::new();
        for (path, attribute) in driven {
            if !is_of_a_light_alone(path, attribute) || shining.contains_key(path) {
                continue;
            }
            let stage = self.stage_to_place([path.as_str()])?;
            let prim = defined_prim(stage, path)?;
            if self.is_shared(prim.path())? {
                return Ok(None);
            }
            let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
            let type_name = type_name.as_ref().map(tf::Token::as_str);
            let type_name = type_name.unwrap_or_default();
            if !LIGHTS_THAT_SHINE_ALONE.contains(&type_name) {
                return Ok(None);
            }
            let waiting = self.places_waiting.borrow();
            let values = LightValues {
                prim: &prim,
                said_otherwise: waiting.shines(path),
            };
            let world = waiting.world_transform(stage, prim.path())?;
            let Some(light) = drawn_light(stage, &values, type_name, world)? else {
                return Ok(None);
            };
            shining.insert(
                path.clone(),
                LightShining {
                    light,
                    is_hidden: waiting.hides(prim.path()) || is_invisible(stage, prim.path())?,
                },
            );
        }
        Ok(Some(shining))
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
