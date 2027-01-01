// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Places an override layer moves prims to that the stage has yet to take in. The first opinion of
//! a prim has the stage compose every instance below it again, which in a big scene takes longer
//! than many pictures, so the prims are placed from the override layer's values themselves and the
//! stage takes the layer in once something else of it is read.

use std::collections::HashMap;

use openusd::gf::Mat4d;
use openusd::{sdf, tf, usd, vt};

use super::SceneStage;
use super::kept_geometry::LayerOpinions;
use super::played_animation::MatrixPlayed;
use crate::scene_drawing::{
    XFORM_OP_ORDER, ancestors_and_self, is_face_anchor, local_transform_by, matrix_with_the_value,
    operation_matrix, order_of, world_transform_by,
};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::is_under_what_nodes_add;

/// What an override layer the stage has yet to take in places.
#[derive(Default)]
pub(super) struct PlacesWaiting {
    /// What that layer says; `None` while the stage holds the newest.
    overrides: Option<LayerOpinions>,
    /// Each prim it places otherwise than the stage, or did since the stage took one in.
    prims: HashMap<String, PlaceWaiting>,
}

#[derive(Default)]
struct PlaceWaiting {
    /// Its `xformOpOrder`: `None` while the stage says it.
    order: Option<Vec<tf::Token>>,
    /// The matrix of each of its transform operations, by name, shared with the prims it places.
    operations: HashMap<String, MatrixPlayed>,
}

/// One attribute that places a prim as an override layer has it, or as the stage does where that is
/// `None`.
enum PlacedBy {
    Order(Option<Vec<tf::Token>>),
    Operation(Option<Mat4d>),
}

impl PlacedBy {
    /// What `now` makes of `attribute` of the prim at `path` on a stage holding `held`, or `None`
    /// where only the stage itself can say.
    fn of(
        (path, attribute): (&str, &str),
        now: &LayerOpinions,
        held: &LayerOpinions,
    ) -> Result<Option<Self>, SceneRefusal> {
        let is_the_order = attribute == XFORM_OP_ORDER;
        let Some(value) = now.value_of(path, attribute) else {
            // What is weaker than the override layer says it, which the stage reads only where
            // it holds no opinion over that.
            return Ok(
                (held.value_of(path, attribute).is_none()).then_some(if is_the_order {
                    Self::Order(None)
                } else {
                    Self::Operation(None)
                }),
            );
        };
        Ok(match value {
            vt::Value::TokenVec(order) if is_the_order => Some(Self::Order(Some(order.clone()))),
            _ if is_the_order => None,
            value => {
                matrix_with_the_value(attribute, value)?.map(|matrix| Self::Operation(Some(matrix)))
            }
        })
    }
}

impl PlacesWaiting {
    /// What the newest override layer says, where the stage has yet to take it in.
    pub(super) fn overrides(&self) -> Option<&LayerOpinions> {
        self.overrides.as_ref()
    }

    pub(super) fn place(&self, path: &str) -> bool {
        self.prims.contains_key(path)
    }

    /// Whether one of them places the prim at `path`, itself or from above it.
    fn reach(&self, path: &sdf::Path) -> bool {
        ancestors_and_self(path).any(|at| self.place(at.as_str()))
    }

    /// Each attribute they place a prim by, as `(prim, attribute)`.
    pub(super) fn attributes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.prims.iter().flat_map(|(path, place)| {
            (place.operations.keys().map(String::as_str))
                .chain([XFORM_OP_ORDER])
                .map(move |attribute| (path.as_str(), attribute))
        })
    }

    /// The matrix of each transform operation, by its prim's path and its name.
    pub(super) fn matrices(&self) -> impl Iterator<Item = ((&str, &str), &MatrixPlayed)> {
        self.prims.iter().flat_map(|(path, place)| {
            (place.operations.iter()).map(move |(name, matrix)| ((path.as_str(), &**name), matrix))
        })
    }

    /// The `xformOpOrder` of `prim`.
    pub(super) fn order_of(&self, prim: &usd::Prim) -> Result<Vec<tf::Token>, SceneRefusal> {
        match self.prims.get(prim.path().as_str()) {
            Some(PlaceWaiting {
                order: Some(order), ..
            }) => Ok(order.clone()),
            _ => order_of(prim),
        }
    }

    /// The transform the prim at `path` of `stage` composes to through its parents.
    pub(super) fn world_transform(
        &self,
        stage: &usd::Stage,
        path: &sdf::Path,
    ) -> Result<Mat4d, SceneRefusal> {
        world_transform_by(stage, path, |prim| {
            let place = self.prims.get(prim.path().as_str());
            local_transform_by(&self.order_of(prim)?, |name| {
                match place.and_then(|place| place.operations.get(name)?.get()) {
                    Some(matrix) => Ok(Some(matrix)),
                    None => operation_matrix(prim, name, None),
                }
            })
        })
    }

    /// Place what `changed` names, each other prim as the stage does, and say whether the prims
    /// that move must be read again for it.
    fn replace(
        &mut self,
        overrides: LayerOpinions,
        changed: Vec<(String, String, PlacedBy)>,
    ) -> bool {
        let mut orders: HashMap<String, Option<Vec<tf::Token>>> = HashMap::new();
        for place in self.prims.values() {
            for matrix in place.operations.values() {
                matrix.set(None);
            }
        }
        let mut must_be_read_again = false;
        for (path, attribute, placed_by) in changed {
            let place = self.prims.entry(path.clone()).or_insert_with(|| {
                must_be_read_again = true;
                PlaceWaiting::default()
            });
            match placed_by {
                PlacedBy::Order(order) => {
                    orders.insert(path, order);
                }
                PlacedBy::Operation(matrix) => {
                    (place.operations.entry(attribute))
                        .or_insert_with(|| {
                            must_be_read_again = true;
                            MatrixPlayed::default()
                        })
                        .set(matrix);
                }
            }
        }
        for (path, place) in &mut self.prims {
            let order = orders.remove(path).flatten();
            must_be_read_again |= order != place.order;
            place.order = order;
        }
        self.overrides = Some(overrides);
        must_be_read_again
    }
}

impl SceneStage {
    /// Replace the override layer with `overrides_usda` where all it changes is where prims stand,
    /// without the stage taking it in until something else of the stage is read: `prims_moved` and
    /// `pivot_and_axes_of` place them from what it says. Hands back whether it did; where not,
    /// nothing changed and [`Self::replace_overrides`] takes it up.
    pub fn move_by_overrides(&self, overrides_usda: &str) -> Result<bool, SceneRefusal> {
        let candidate = self.candidate_override_layer(overrides_usda)?;
        let Some(now) = LayerOpinions::of_the_file(&candidate)? else {
            return Ok(false);
        };
        let held = self.override_opinions_the_stage_holds()?;
        let Some(places) = now.places_differing_from(&held) else {
            return Ok(false);
        };
        if !self.stand_alone(&places)? {
            return Ok(false);
        }
        let attributes = places
            .iter()
            .map(|(path, attribute)| (&**path, &**attribute));
        if self.driven_among(attributes)?.is_some() {
            return Ok(false);
        }
        let mut changed = Vec::with_capacity(places.len());
        for (path, attribute) in places {
            if is_under_what_nodes_add(&path) {
                return Ok(false);
            }
            let Some(placed_by) = PlacedBy::of((&path, &attribute), &now, &held)? else {
                return Ok(false);
            };
            changed.push((path, attribute, placed_by));
        }
        self.keep_as_the_override_layers_file(&candidate)?;
        if self.places_waiting.borrow_mut().replace(now, changed) {
            self.forget_the_moved_prims();
        }
        Ok(true)
    }

    /// The stage, with everything the animations being played have moved written into it, and the
    /// places an override layer moves prims to where the stage takes them in to be read.
    pub(super) fn stage(&self) -> Result<&usd::Stage, SceneRefusal> {
        if self.places_waiting.borrow().overrides.is_some() {
            self.held_override_layer()?
                .reload(true)
                .map_err(SceneRefusal::stage)?;
            self.forget_the_places_waiting();
        }
        self.stage_but_for_places_waiting()
    }

    /// The stage to read what is at `path` of where the places waiting do not reach it, which
    /// leaves them waiting.
    pub(super) fn stage_at(&self, path: &str) -> Result<&usd::Stage, SceneRefusal> {
        let is_reached = sdf::Path::new(path)
            .is_ok_and(|path| path.is_abs() && self.places_waiting.borrow().reach(&path));
        if is_reached {
            self.stage()
        } else {
            self.stage_but_for_places_waiting()
        }
    }

    /// The stage to place the prims at `paths` on, with the places waiting over it: one under a face
    /// anchor stands where the stage has the camera that sees the face.
    pub(super) fn stage_to_place<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Result<&usd::Stage, SceneRefusal> {
        let stage = self.stage_but_for_places_waiting()?;
        if self.places_waiting.borrow().overrides.is_none() {
            return Ok(stage);
        }
        for path in paths {
            let Some(path) = sdf::Path::new(path).ok().filter(sdf::Path::is_abs) else {
                continue;
            };
            for at in ancestors_and_self(&path) {
                if is_face_anchor(&stage.prim(at).map_err(SceneRefusal::stage)?)? {
                    return self.stage();
                }
            }
        }
        Ok(stage)
    }

    /// Have the stage take in the places waiting where they place the prim at `path`.
    pub(super) fn take_in_what_places(&self, path: &str) -> Result<(), SceneRefusal> {
        if self.places_waiting.borrow().place(path) {
            self.stage()?;
        }
        Ok(())
    }

    /// Have the stage say every place, once it holds the override layer that does.
    pub(super) fn forget_the_places_waiting(&self) {
        if self.places_waiting.take().overrides.is_some() {
            self.forget_the_moved_prims();
        }
    }
}
