// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where the meshes, lights and cameras under prims a wire only moves stand now, read from the stage without drawing
//! it again.

use std::collections::HashMap;

use openusd::gf::Mat4d;
use openusd::{tf, usd};

use super::SceneStage;
use super::played_animation::MatrixPlayed;
use crate::scene_drawing::{
    DRAWN_TYPES, FACE_ANCHOR, HEAD_TRANSFORM, OrderEntry, ancestors_and_self, as_it_applies,
    is_a_transform_operation, local_transform_in_order, operation_matrix, order_of,
    world_transform,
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
    /// The transform operations that move them, as `(prim, attribute)`, as they were last named.
    driven: Vec<(String, String)>,
    /// The same by their prims' paths. These alone are read again.
    moved: HashMap<String, Vec<String>>,
    /// Each prim at or under one of them, each after its parent.
    placed: Vec<PrimToPlace>,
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
    /// The prims `driven` moves in `stage`, by the matrices in `played` where an animation does, or
    /// `None` where one is or holds something only a drawing of the stage places.
    fn of(
        stage: &usd::Stage,
        driven: &[(String, String)],
        played: &HashMap<(&str, &str), &MatrixPlayed>,
    ) -> Result<Option<Self>, SceneRefusal> {
        let mut moved: HashMap<String, Vec<String>> = HashMap::new();
        for (path, attribute) in driven {
            moved
                .entry(path.clone())
                .or_default()
                .push(attribute.clone());
        }
        let mut placed = Vec::new();
        let mut waiting = Vec::new();
        for path in moved.keys() {
            let prim = defined_prim(stage, path)?;
            // One under another that moves is reached from that.
            if (ancestors_and_self(prim.path()).skip(1)).any(|at| moved.contains_key(at.as_str())) {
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
            let own = match moved.get(prim.path().as_str()) {
                Some(moving) => OwnTransform::moving(&prim, &order, moving, played)?,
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
        Ok(Some(Self {
            driven: driven.to_vec(),
            moved,
            placed,
        }))
    }

    /// Whether these are what `driven` moves.
    fn are_moved_by(&self, driven: &[(String, String)]) -> bool {
        // Named in the order they were, or read again.
        self.driven == driven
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
            let stage = self.stage()?;
            let played = self.played_animations.borrow();
            *kept = MovedPrims::of(stage, driven, &played.matrices())?;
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
        let is_read_again = |kept: &MovedPrims| {
            (kept.moved.get(prim_path))
                .is_some_and(|moving| moving.iter().any(|of| of == attribute))
        };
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
