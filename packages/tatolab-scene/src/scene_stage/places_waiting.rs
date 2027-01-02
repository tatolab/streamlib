// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Places an override layer moves prims to, prims it hides or shows and how it has lights shine, that
//! the stage has yet to take in. The first opinion of a prim has the stage compose every instance
//! below it again, which in a big scene takes longer than many pictures, so these are read from the
//! override layer's values themselves and the stage takes the layer in once something else of it is
//! read.

use std::collections::HashMap;

use openusd::gf::Mat4d;
use openusd::{sdf, tf, usd, vt};

use super::SceneStage;
use super::kept_geometry::{LayerOpinions, VALUE_TYPE_FIELD};
use super::moved_by_overrides::is_animated;
use super::played_animation::MatrixPlayed;
use crate::scene_drawing::lights_and_camera::{
    LIGHTS_THAT_SHINE_ALONE, is_read_of_a_light, says_how_a_light_shines,
};
use crate::scene_drawing::{
    INVISIBLE, VISIBILITY, XFORM_OP_ORDER, ancestors_and_self, is_face_anchor, is_invisible,
    local_transform_by, matrix_with_the_value, operation_matrix, order_of, world_transform_by,
};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::{defined_prim, is_under_what_nodes_add};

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
    /// Whether the layer hides it, and every prim under it, where the stage shows it; `None` where
    /// no layer has said since the stage took one in.
    hides: Option<bool>,
    /// Each attribute of the light it is that the layer has say otherwise how that shines.
    shines: HashMap<String, vt::Value>,
}

/// How an override layer places one prim, each part as the stage has it where that is `None`.
#[derive(Default)]
struct PlaceSaid {
    order: Option<Vec<tf::Token>>,
    operations: Vec<(String, Option<Mat4d>)>,
    hides: Option<bool>,
    shines: HashMap<String, vt::Value>,
}

impl PlaceWaiting {
    /// Whether the layer places, hides or shows the prim, not only has it shine.
    fn places_or_hides(&self) -> bool {
        self.order.is_some() || !self.operations.is_empty() || self.hides.is_some()
    }
}

/// How `now` places each prim `places` names, as `(prim, attribute)`, by its path, on a stage whose
/// override layer says `held`; `None` where only the stage itself can say of one.
fn places_said(
    places: &[(String, String)],
    now: &LayerOpinions,
    held: &LayerOpinions,
) -> Result<Option<HashMap<String, PlaceSaid>>, SceneRefusal> {
    let mut said: HashMap<String, PlaceSaid> = HashMap::new();
    for (path, attribute) in places {
        let value = now.value_of(path, attribute);
        // What is weaker than the override layer says it then, which the stage reads only where
        // the one it holds says nothing over that.
        if value.is_none() && held.value_of(path, attribute).is_some() {
            return Ok(None);
        }
        let place = said.entry(path.clone()).or_default();
        if attribute == XFORM_OP_ORDER {
            place.order = match value {
                Some(vt::Value::TokenVec(order)) => Some(order.clone()),
                Some(_) => return Ok(None),
                None => None,
            };
            continue;
        }
        if attribute == VISIBILITY {
            place.hides = Some(match value {
                Some(vt::Value::Token(said)) => said.as_str() == INVISIBLE,
                Some(_) => return Ok(None),
                None => false,
            });
            continue;
        }
        if says_how_a_light_shines(attribute) {
            match value {
                Some(value) if is_read_of_a_light(value) => {
                    place.shines.insert(attribute.clone(), value.clone());
                }
                Some(_) => return Ok(None),
                None => {}
            }
            continue;
        }
        let matrix = match value {
            Some(value) => match matrix_with_the_value(attribute, value)? {
                Some(matrix) => Some(matrix),
                None => return Ok(None),
            },
            None => None,
        };
        place.operations.push((attribute.clone(), matrix));
    }
    Ok(Some(said))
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

    /// Each prim the layer hides or shows, or did since the stage took one in, by its path.
    pub(super) fn hidden_or_shown(&self) -> impl Iterator<Item = &str> {
        (self.prims.iter())
            .filter(|(_, place)| place.hides.is_some())
            .map(|(path, _)| path.as_str())
    }

    /// Whether the prim at `path` is one of those.
    pub(super) fn hides_or_shows(&self, path: &str) -> bool {
        (self.prims.get(path)).is_some_and(|place| place.hides.is_some())
    }

    /// Whether the layer hides the prim at `path`, itself or from above it, where the stage shows it.
    pub(super) fn hides(&self, path: &sdf::Path) -> bool {
        ancestors_and_self(path)
            .any(|at| (self.prims.get(at.as_str())).is_some_and(|place| place.hides == Some(true)))
    }

    /// What the layer says otherwise of how the light at `path` shines, by its attribute.
    pub(super) fn shines(&self, path: &str) -> Option<&HashMap<String, vt::Value>> {
        self.prims.get(path).map(|place| &place.shines)
    }

    /// Each prim they place, hide or show, by its path.
    fn placed_or_hidden(&self) -> impl Iterator<Item = (&String, &PlaceWaiting)> {
        (self.prims.iter()).filter(|(_, place)| place.places_or_hides())
    }

    /// Each attribute they place, hide or show a prim by, as `(prim, attribute)`.
    pub(super) fn attributes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.placed_or_hidden().flat_map(|(path, place)| {
            (place.operations.keys().map(String::as_str))
                .chain([XFORM_OP_ORDER])
                .chain(place.hides.map(|_| VISIBILITY))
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

    /// Place the prims `said` names as it has them and every other as the stage does, and hand back
    /// whether the prims that move must be read again for it.
    fn replace(&mut self, overrides: LayerOpinions, mut said: HashMap<String, PlaceSaid>) -> bool {
        let mut must_be_read_again = false;
        for path in said.keys() {
            self.prims.entry(path.clone()).or_default();
        }
        for (path, place) in &mut self.prims {
            let PlaceSaid {
                order,
                operations,
                hides,
                shines,
            } = said.remove(path).unwrap_or_default();
            must_be_read_again |= hides.is_some() && place.hides.is_none();
            place.hides = hides.or(place.hides.map(|_| false));
            must_be_read_again |= order != place.order;
            place.order = order;
            place.shines = shines;
            for matrix in place.operations.values() {
                matrix.set(None);
            }
            for (name, matrix) in operations {
                must_be_read_again |= !place.operations.contains_key(&name);
                place.operations.entry(name).or_default().set(matrix);
            }
        }
        self.overrides = Some(overrides);
        must_be_read_again
    }
}

/// Whether the prim at `path` of `stage` is or is under a face anchor, which stands where the stage
/// has the camera that sees the face.
fn stands_by_a_face_anchor(stage: &usd::Stage, path: &sdf::Path) -> Result<bool, SceneRefusal> {
    for at in ancestors_and_self(path) {
        if is_face_anchor(&stage.prim(at).map_err(SceneRefusal::stage)?)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The types that hold three floats and say what these are.
const THREE_FLOATS_WITH_A_ROLE: [&str; 4] = ["color3f", "normal3f", "point3f", "vector3f"];

/// Whether attributes declared `one` and `other` hold values of one type.
fn hold_one_type(one: &vt::Value, other: &vt::Value) -> bool {
    let are_three_floats = |declared: &vt::Value| {
        matches!(declared, vt::Value::Token(name)
            if name.as_str() == "float3" || THREE_FLOATS_WITH_A_ROLE.contains(&name.as_str()))
    };
    one == other || (are_three_floats(one) && are_three_floats(other))
}

/// The path `path` writes, where it is one of a prim from the root.
fn whole_path(path: &str) -> Option<sdf::Path> {
    sdf::Path::new(path).ok().filter(sdf::Path::is_abs)
}

impl SceneStage {
    /// Replace the override layer with `overrides_usda` where all it changes is where prims stand,
    /// which of those the stage shows are hidden and how lights shine, without the stage taking it in
    /// until something else of the stage is read: `prims_moved` and `pivot_and_axes_of` go by what it
    /// says. Hands back whether it did; where not,
    /// nothing changed and [`Self::replace_overrides`] takes it up.
    pub fn move_by_overrides(&self, overrides_usda: &str) -> Result<bool, SceneRefusal> {
        let candidate = self.candidate_override_layer(overrides_usda)?;
        let Some(now) = LayerOpinions::of_the_file(&candidate)? else {
            return Ok(false);
        };
        let held = self.override_opinions_the_stage_holds()?;
        let Some(places) = self.places_alone_differing(&now, &held)? else {
            return Ok(false);
        };
        let attributes = || (places.iter()).map(|(path, attribute)| (&**path, &**attribute));
        if attributes().any(|(path, _)| is_under_what_nodes_add(path))
            || self.driven_among(attributes())?.is_some()
            || !self.are_declared_as_in(&now, attributes())?
            || self.hides_any_of(attributes())?
            || !self.have_lights_alone_shine(attributes())?
        {
            return Ok(false);
        }
        let Some(said) = places_said(&places, &now, &held)? else {
            return Ok(false);
        };
        self.keep_as_the_override_layers_file(&candidate)?;
        if self.places_waiting.borrow_mut().replace(now, said) {
            self.forget_the_moved_prims();
        }
        Ok(true)
    }

    /// Whether the stage, as it was before what waits, hides any prim of those `attributes`, as
    /// `(prim, attribute)`, says the visibility of: what is under it is in no drawing to show again.
    fn hides_any_of<'a>(
        &self,
        attributes: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<bool, SceneRefusal> {
        let stage = self.stage_but_for_places_waiting()?;
        for (path, attribute) in attributes {
            if attribute == VISIBILITY && is_invisible(stage, defined_prim(stage, path)?.path())? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether each of `attributes`, as `(prim, attribute)`, that says how a light shines is of one a
    /// drawing can have shine otherwise alone, which no animation plays.
    fn have_lights_alone_shine<'a>(
        &self,
        attributes: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<bool, SceneRefusal> {
        let stage = self.stage_but_for_places_waiting()?;
        for (path, attribute) in attributes.filter(|(_, name)| says_how_a_light_shines(name)) {
            let prim = defined_prim(stage, path)?;
            let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
            let type_name = type_name.as_ref().map_or("", tf::Token::as_str);
            if !LIGHTS_THAT_SHINE_ALONE.contains(&type_name)
                || is_animated(&prim.attribute(attribute))?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether every layer of the stage declares each of `attributes`, as `(prim, attribute)`, of the
    /// type `layer` does, whatever its role: one of another may be read from under the strongest.
    fn are_declared_as_in<'a>(
        &self,
        layer: &LayerOpinions,
        mut attributes: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<bool, SceneRefusal> {
        let stage = self.stage_but_for_places_waiting()?;
        attributes.try_fold(true, |so_far, (path, attribute)| {
            let Some(declared) = layer.value_type_of(path, attribute) else {
                return Ok(so_far);
            };
            let specs = (defined_prim(stage, path)?.attribute(attribute))
                .property_stack()
                .map_err(SceneRefusal::stage)?;
            Ok(so_far
                && specs.iter().all(|spec| {
                    let held = spec.layer.borrow();
                    let value_type = held.data().field(&spec.path, VALUE_TYPE_FIELD);
                    value_type.map_or(true, |value_type| hold_one_type(&value_type, declared))
                }))
        })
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

    /// The stage to read what is at `path` of, with the places waiting taken in only where they reach
    /// it.
    pub(super) fn stage_at(&self, path: &str) -> Result<&usd::Stage, SceneRefusal> {
        let stage = self.stage_to_place([path])?;
        let is_reached =
            whole_path(path).is_some_and(|path| self.places_waiting.borrow().reach(&path));
        if is_reached { self.stage() } else { Ok(stage) }
    }

    /// The stage to place the prims at `paths` and those waiting on, with the places waiting over
    /// it, which it has taken in where one of those stands by a face anchor.
    pub(super) fn stage_to_place<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Result<&usd::Stage, SceneRefusal> {
        let stage = self.stage_but_for_places_waiting()?;
        let to_place: Vec<sdf::Path> = {
            let waiting = self.places_waiting.borrow();
            if waiting.overrides.is_none() {
                return Ok(stage);
            }
            let waiting = (waiting.placed_or_hidden()).filter_map(|(path, _)| whole_path(path));
            (paths.into_iter().filter_map(whole_path))
                .chain(waiting)
                .collect()
        };
        for path in &to_place {
            if stands_by_a_face_anchor(stage, path)? {
                return self.stage();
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
        let taken_in = self.places_waiting.take();
        if taken_in.hidden_or_shown().next().is_some() {
            self.forget_the_drawn_prims();
        }
        if taken_in.overrides.is_some() {
            self.forget_the_moved_prims();
        }
    }
}
